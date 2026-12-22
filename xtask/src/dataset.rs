//! `cargo xtask dataset`: training data for the learned symbol detector
//! (PLAN.md M6). Every page MuseScore exported as a vector PDF draws its
//! noteheads, rests, clefs, accidentals and so on as glyphs of a SMuFL
//! font, which gives each one an exact class and box in the page image
//! rendered from the same score. Stems, barlines, beams, ties and text
//! regions come from the SVG labels (`cargo xtask labels`). The scan-like
//! `page-N.degraded.jpg` copies get the same boxes, moved by the scale
//! and rotation they were made with.
//!
//! Writes `train.jsonl`, `val.jsonl` and `test.jsonl` (one page image per
//! line) and `classes.json` under `corpus/dataset/`. The images stay
//! where they are; lines name them relative to the corpus root. Units in
//! the corpus's test split go to `test` and are never trained on; a
//! quarter of the dev titles, chosen by title, are held out as `val`.

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::degrade::DegradeParams;
use crate::labels::PageLabels;
use crate::util::{norm, page_files, seed_of};

#[derive(clap::Args)]
pub struct Args {
    /// Corpus directory [default: <workspace>/corpus]
    #[arg(long)]
    root: Option<PathBuf>,
    /// Output directory [default: <corpus>/dataset]
    #[arg(long)]
    out: Option<PathBuf>,
    /// Only units whose directory contains this text
    #[arg(long)]
    only: Option<String>,
}

/// The detector's classes, in output order.
pub const CLASSES: &[&str] = &[
    "noteheadBlack",
    "noteheadHalf",
    "noteheadWhole",
    "noteheadXBlack",
    "noteheadXHollow",
    "noteheadSlash",
    "noteheadSlashHollow",
    "augmentationDot",
    "flag8thUp",
    "flag8thDown",
    "flag16thUp",
    "flag16thDown",
    "flag32ndUp",
    "flag32ndDown",
    "accidentalFlat",
    "accidentalNatural",
    "accidentalSharp",
    "accidentalDoubleSharp",
    "accidentalDoubleFlat",
    "accidentalParens",
    "clefG",
    "clefG8vb",
    "clefF",
    "clefC",
    "clefPercussion",
    "clefTab",
    "timeSig0",
    "timeSig1",
    "timeSig2",
    "timeSig3",
    "timeSig4",
    "timeSig5",
    "timeSig6",
    "timeSig7",
    "timeSig8",
    "timeSig9",
    "timeSigCommon",
    "timeSigCut",
    "restWhole",
    "restHalf",
    "restQuarter",
    "rest8th",
    "rest16th",
    "rest32nd",
    "restMultiBar",
    "repeat1Bar",
    "repeat2Bars",
    "repeat4Bars",
    "repeatDot",
    "segno",
    "coda",
    "fermata",
    "accent",
    "staccato",
    "tenuto",
    "marcato",
    "dynamicP",
    "dynamicM",
    "dynamicF",
    "dynamicS",
    "dynamicZ",
    "dynamicR",
    "dynamicPP",
    "dynamicMP",
    "dynamicMF",
    "dynamicFF",
    "dynamicOther",
    "metNote",
    "brace",
    "tuplet",
    "stem",
    "barline",
    "beam",
    "ledger",
    "tie",
    "hairpin",
    "volta",
    "chordText",
    "lyricsText",
    "rehearsalText",
    "text",
    "tuplet2",
    "tuplet3",
    "tuplet4",
    "tuplet5",
    "tuplet6",
    "tuplet7",
    "tuplet8",
    "tuplet9",
    "trill",
    "trillLine",
    "shortTrill",
    "mordent",
    "turn",
    "invertedTurn",
    "stopped",
    "open",
    "breath",
    "caesura",
    // Falls, doits, scoops and plops, by which way they go from left to
    // right; which it is, the side of the note it's on tells.
    "slideUp",
    "slideUpWavy",
    "slideDown",
    "slideDownWavy",
    "glissando",
    "glissandoWavy",
];

/// The class of a SMuFL glyph.
fn glyph_class(ch: char) -> Option<&'static str> {
    Some(match ch as u32 {
        0xE0A4 => "noteheadBlack",
        0xE0A3 => "noteheadHalf",
        0xE0A0..=0xE0A2 => "noteheadWhole",
        0xE0A9..=0xE0AA | 0xE0B3 | 0xE0B4 => "noteheadXBlack",
        0xE0A6..=0xE0A8 => "noteheadXHollow",
        0xE100 | 0xE101 | 0xE104 => "noteheadSlash",
        0xE102 | 0xE103 => "noteheadSlashHollow",
        0xE1E7 => "augmentationDot",
        0xE240 => "flag8thUp",
        0xE241 => "flag8thDown",
        0xE242 => "flag16thUp",
        0xE243 => "flag16thDown",
        0xE244 => "flag32ndUp",
        0xE245 => "flag32ndDown",
        0xE260 => "accidentalFlat",
        0xE261 => "accidentalNatural",
        0xE262 => "accidentalSharp",
        0xE263 => "accidentalDoubleSharp",
        0xE264 => "accidentalDoubleFlat",
        0xE26A | 0xE26B => "accidentalParens",
        0xE050 => "clefG",
        0xE052 => "clefG8vb",
        0xE062 | 0xE064 => "clefF",
        0xE05C => "clefC",
        0xE069 => "clefPercussion",
        0xE06D => "clefTab",
        c @ 0xE080..=0xE089 => [
            "timeSig0", "timeSig1", "timeSig2", "timeSig3", "timeSig4", "timeSig5", "timeSig6",
            "timeSig7", "timeSig8", "timeSig9",
        ][(c - 0xE080) as usize],
        0xE08A => "timeSigCommon",
        0xE08B => "timeSigCut",
        0xE4E2 | 0xE4E3 => "restWhole",
        0xE4E4 => "restHalf",
        0xE4E5 => "restQuarter",
        0xE4E6 => "rest8th",
        0xE4E7 => "rest16th",
        0xE4E8 => "rest32nd",
        0xE4EE..=0xE4F2 => "restMultiBar",
        0xE500 => "repeat1Bar",
        0xE501 => "repeat2Bars",
        0xE502 => "repeat4Bars",
        0xE044 => "repeatDot",
        0xE047 => "segno",
        0xE048 => "coda",
        0xE4C0..=0xE4C9 => "fermata",
        0xE4A0 | 0xE4A1 => "accent",
        0xE4A2 | 0xE4A3 => "staccato",
        0xE4A4 | 0xE4A5 => "tenuto",
        0xE4AC | 0xE4AD => "marcato",
        0xE566 => "trill",
        0xE56C => "shortTrill",
        0xE56D => "mordent",
        0xE567 => "turn",
        0xE568 | 0xE569 => "invertedTurn",
        0xE5E5 => "stopped",
        0xE5E7 => "open",
        0xE4CE..=0xE4D0 | 0xE4D5 => "breath",
        0xE4D1..=0xE4D4 => "caesura",
        0xE520 => "dynamicP",
        0xE521 => "dynamicM",
        0xE522 => "dynamicF",
        0xE524 => "dynamicS",
        0xE525 => "dynamicZ",
        0xE523 => "dynamicR",
        0xE52B => "dynamicPP",
        0xE52C => "dynamicMP",
        0xE52D => "dynamicMF",
        0xE52F => "dynamicFF",
        0xE526..=0xE54F => "dynamicOther",
        0xECA0..=0xECB7 => "metNote",
        0xE000 => "brace",
        _ => return None,
    })
}

/// The class of a MuseScore SVG element, for what the PDF draws as lines
/// and shapes rather than glyphs.
fn label_class(class: &str) -> Option<&'static str> {
    Some(match class {
        "Stem" => "stem",
        "BarLine" => "barline",
        "Beam" => "beam",
        "LedgerLine" => "ledger",
        "TieSegment" | "PartialTieSegment" | "SlurSegment" => "tie",
        "HairpinSegment" => "hairpin",
        "VoltaSegment" => "volta",
        "Tuplet" => "tuplet",
        "Harmony" => "chordText",
        "Lyrics" => "lyricsText",
        "RehearsalMark" => "rehearsalText",
        "Tempo"
        | "StaffText"
        | "SystemText"
        | "Text"
        | "Expression"
        | "Marker"
        | "Jump"
        | "InstrumentName"
        | "GradualTempoChangeSegment" => "text",
        _ => return None,
    })
}

/// A PDF's examples and the split they belong to.
type Split = (String, Vec<Example>);

#[derive(Serialize)]
struct Example {
    /// Relative to the corpus root.
    image: String,
    width: u32,
    height: u32,
    unit: String,
    /// "default" or the style variant's name.
    style: String,
    degraded: bool,
    /// The distance between staff lines in image pixels (the most common
    /// music-font size, a quarter of it), or 0 for a page without music.
    staff_space: f32,
    /// `[class, x0, y0, x1, y1]` in image pixels.
    boxes: Vec<(u16, f32, f32, f32, f32)>,
    /// What the text boxes on one line say: `[class, x0, y0, x1, y1]`
    /// and the text, for the text reader.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    texts: Vec<(u16, f32, f32, f32, f32, String)>,
}

pub fn run(args: Args) -> Result<()> {
    let root = args.root.clone().unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("corpus")
    });
    let scores = root.join("scores");
    if !scores.is_dir() {
        bail!(
            "{} not found; build the corpus first with `cargo xtask corpus`",
            scores.display()
        );
    }
    let out = args.out.clone().unwrap_or_else(|| root.join("dataset"));
    std::fs::create_dir_all(&out)?;

    // Every directory with a vector PDF: a unit's own, or a style variant's.
    let dirs: Vec<PathBuf> = walkdir::WalkDir::new(&scores)
        .into_iter()
        .flatten()
        .filter(|e| e.file_name() == "score.pdf")
        .filter_map(|e| e.path().parent().map(Path::to_path_buf))
        .filter(|d| {
            args.only
                .as_ref()
                .is_none_or(|o| d.to_string_lossy().contains(o.as_str()))
        })
        .collect();
    eprintln!("Labelling the pages of {} PDFs…", dirs.len());

    let results: Vec<(PathBuf, Result<Split>)> = dirs
        .par_iter()
        .map(|d| (d.clone(), examples(&root, d)))
        .collect();

    let mut files: BTreeMap<String, std::io::BufWriter<std::fs::File>> = BTreeMap::new();
    let mut per_class = vec![0usize; CLASSES.len()];
    let mut per_split: BTreeMap<String, usize> = BTreeMap::new();
    let mut failed = 0;
    for (dir, result) in results {
        let (split, examples) = match result {
            Ok(r) => r,
            Err(e) => {
                failed += 1;
                eprintln!("{}: {e:#}", dir.display());
                continue;
            }
        };
        let f = match files.entry(split.clone()) {
            std::collections::btree_map::Entry::Occupied(f) => f.into_mut(),
            std::collections::btree_map::Entry::Vacant(v) => v.insert(std::io::BufWriter::new(
                std::fs::File::create(out.join(format!("{split}.jsonl")))?,
            )),
        };
        for ex in examples {
            if !ex.degraded {
                for b in &ex.boxes {
                    per_class[b.0 as usize] += 1;
                }
            }
            *per_split.entry(split.clone()).or_default() += 1;
            serde_json::to_writer(&mut *f, &ex)?;
            f.write_all(b"\n")?;
        }
    }
    for f in files.values_mut() {
        f.flush()?;
    }
    std::fs::write(
        out.join("classes.json"),
        serde_json::to_vec_pretty(CLASSES)?,
    )?;

    println!("written to {}", out.display());
    for (split, n) in &per_split {
        println!("  {split}: {n} page images");
    }
    println!("\nsymbols (clean pages only):");
    for (class, n) in CLASSES.iter().zip(&per_class) {
        println!("  {n:>8}  {class}");
    }
    if failed > 0 {
        bail!("{failed} PDF(s) failed");
    }
    Ok(())
}

/// The split a unit's examples go to, from its `meta.json`.
pub fn split_of(unit_dir: &Path) -> Result<(String, String)> {
    let meta: serde_json::Value = serde_json::from_slice(
        &std::fs::read(unit_dir.join("meta.json"))
            .with_context(|| format!("reading {}/meta.json", unit_dir.display()))?,
    )?;
    let id = meta["id"].as_str().unwrap_or_default().to_string();
    let title = meta["title"].as_str().unwrap_or_default();
    let split = match meta["split"].as_str() {
        Some("test") => "test",
        _ if seed_of(&format!("detector#{}", norm(title))).is_multiple_of(4) => "val",
        _ => "train",
    };
    Ok((split.into(), id))
}

/// The examples for every page of the PDF in `dir`, and their split.
fn examples(root: &Path, dir: &Path) -> Result<Split> {
    let variant = dir.parent().filter(|p| p.ends_with("variants"));
    let unit_dir = variant.and_then(Path::parent).unwrap_or(dir);
    let style = match variant {
        Some(_) => dir.file_name().unwrap().to_string_lossy().into_owned(),
        None => "default".into(),
    };
    let (split, unit) = split_of(unit_dir)?;
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(unit_dir.join("meta.json"))?)?;
    let degraded: Vec<DegradeParams> = match variant {
        Some(_) => vec![],
        None => serde_json::from_value(meta["degraded"].clone()).unwrap_or_default(),
    };

    let pdf = transcribr_vector::extract(std::fs::read(dir.join("score.pdf"))?)
        .map_err(anyhow::Error::msg)?;
    let pngs = page_files(dir, "page", "png");
    if pngs.len() != pdf.len() {
        bail!("{} pages in the PDF but {} PNGs", pdf.len(), pngs.len());
    }
    let rel = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };

    let mut out = Vec::new();
    for ((n, png), page) in pngs.iter().zip(&pdf) {
        let (width, height) = image::image_dimensions(png)?;
        // The PDF's frame is 300 dpi; a variant's pages may be rendered
        // at another resolution.
        let k = width as f64 / page.width;
        if (height as f64 / page.height - k).abs() > 0.01 {
            bail!("page {n}: PNG and PDF differ in shape");
        }
        let labels: Option<PageLabels> = std::fs::read(dir.join(format!("page-{n}.labels.json")))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        // The SVG of a few scores doesn't line up with their page; their
        // labels would teach the model boxes beside the ink.
        let heads: Vec<(f64, f64)> = page
            .glyphs
            .iter()
            .filter(|g| glyph_class(g.ch).is_some_and(|c| c.starts_with("notehead")))
            .filter_map(|g| g.bounds)
            .map(|b| (b.center().x * k, b.center().y * k))
            .collect();
        let labels = labels.filter(|l| {
            let ok = lines_up(l, &heads);
            if !ok {
                eprintln!(
                    "{}: page {n}'s SVG labels don't line up; left out",
                    dir.display()
                );
            }
            ok
        });
        let text_boxes: Vec<[f32; 4]> = labels
            .iter()
            .flat_map(|l| &l.symbols)
            .filter(|s| s.class == "Harmony" || s.class == "Tempo")
            .map(|s| s.bbox)
            .collect();

        let mut sizes: Vec<f64> = page
            .glyphs
            .iter()
            .filter(|g| {
                glyph_class(g.ch)
                    .is_some_and(|c| c.starts_with("notehead") || c.starts_with("clef"))
            })
            .map(|g| g.size)
            .collect();
        sizes.sort_by(f64::total_cmp);
        let staff_space = sizes.get(sizes.len() / 2).map_or(0.0, |s| s / 4.0 * k) as f32;
        let mut boxes = Vec::new();
        for g in &page.glyphs {
            let (Some(class), Some(b)) = (glyph_class(g.ch), g.bounds) else {
                continue;
            };
            let b = [b.x0 * k, b.y0 * k, b.x1 * k, b.y1 * k].map(|v| v as f32);
            // Music-font characters inside chord symbols are part of their
            // text, except a tempo mark's note.
            let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            if class != "metNote"
                && text_boxes
                    .iter()
                    .any(|t| t[0] <= cx && cx <= t[2] && t[1] <= cy && cy <= t[3])
            {
                continue;
            }
            boxes.push((class_id(class), b[0], b[1], b[2], b[3]));
        }
        // A tuplet's number is a digit of the text font inside its box.
        let tuplets: Vec<[f32; 4]> = labels
            .iter()
            .flat_map(|l| &l.symbols)
            .filter(|s| s.class == "Tuplet")
            .map(|s| s.bbox)
            .collect();
        for g in &page.glyphs {
            let (Some(n @ '2'..='9'), Some(b)) = (Some(g.ch), g.bounds) else {
                continue;
            };
            let b = [b.x0 * k, b.y0 * k, b.x1 * k, b.y1 * k].map(|v| v as f32);
            let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            if tuplets
                .iter()
                .any(|t| t[0] <= cx && cx <= t[2] && t[1] <= cy && cy <= t[3])
            {
                boxes.push((class_id(&format!("tuplet{n}")), b[0], b[1], b[2], b[3]));
            }
        }
        let mut texts = Vec::new();
        for s in labels.iter().flat_map(|l| &l.symbols) {
            if let Some(class) = label_class(&s.class) {
                let b = s.bbox;
                if class.ends_with("Text") || class == "text" {
                    texts.push((class_id(class), b));
                } else {
                    boxes.push((class_id(class), b[0], b[1], b[2], b[3]));
                }
            }
        }
        for (class, b) in lines_at_notes(page, labels.as_ref(), k) {
            boxes.push((class_id(class), b[0], b[1], b[2], b[3]));
        }
        let mut said = Vec::new();
        for (c, b) in merge_words(texts) {
            boxes.push((c, b[0], b[1], b[2], b[3]));
            if let Some(text) = text_in(page, b, k) {
                said.push((c, b, text));
            }
        }
        let round = |v: f32| (v * 10.0).round() / 10.0;
        let rounded = |boxes: &[(u16, f32, f32, f32, f32)]| {
            boxes
                .iter()
                .map(|&(c, a, b, d, e)| (c, round(a), round(b), round(d), round(e)))
                .collect()
        };

        if let Some(p) = degraded.iter().find(|p| p.page == *n) {
            let jpg = dir.join(format!("page-{n}.degraded.jpg"));
            if jpg.exists() {
                let (w, h) = image::image_dimensions(&jpg)?;
                let moved: Vec<_> = boxes
                    .iter()
                    .map(|&(c, x0, y0, x1, y1)| {
                        let [a, b, d, e] =
                            degrade_box([x0, y0, x1, y1], (width, height), (w, h), p);
                        (c, a, b, d, e)
                    })
                    .collect();
                let texts = said
                    .iter()
                    .map(|(c, b, text)| {
                        let [a, b, d, e] = degrade_box(*b, (width, height), (w, h), p);
                        (*c, round(a), round(b), round(d), round(e), text.clone())
                    })
                    .collect();
                out.push(Example {
                    image: rel(&jpg),
                    width: w,
                    height: h,
                    unit: unit.clone(),
                    style: style.clone(),
                    degraded: true,
                    staff_space: staff_space * w as f32 / width as f32,
                    boxes: rounded(&moved),
                    texts,
                });
            }
        }
        out.push(Example {
            image: rel(png),
            width,
            height,
            unit: unit.clone(),
            style: style.clone(),
            degraded: false,
            staff_space,
            boxes: rounded(&boxes),
            texts: said
                .into_iter()
                .map(|(c, b, text)| (c, round(b[0]), round(b[1]), round(b[2]), round(b[3]), text))
                .collect(),
        });
    }
    Ok((split, out))
}

/// The class and box (image pixels; `k` from the PDF's) of each line drawn
/// from or to a note: a trill's, a fall or the like, a glissando. The SVG
/// `labels` say which of the PDF's lines and curves are those.
fn lines_at_notes(
    page: &transcribr_vector::VectorPage,
    labels: Option<&PageLabels>,
    k: f64,
) -> Vec<(&'static str, [f32; 4])> {
    let boxed = |r: kurbo::Rect, pad: f64| {
        [r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad].map(|v| (v * k) as f32)
    };
    let slide = |up: bool, wavy: bool| match (up, wavy) {
        (true, false) => "slideUp",
        (true, true) => "slideUpWavy",
        (false, false) => "slideDown",
        (false, true) => "slideDownWavy",
    };
    let mut out = Vec::new();
    for g in &page.glyphs {
        if let (Some((up, wavy)), Some(b)) = (transcribr_vector::slide_glyph(g.ch), g.bounds) {
            out.push((slide(up, wavy), boxed(b, 0.0)));
        }
    }

    // A trill's waves are a glyph of their own.
    for (class, waves) in [
        ("trillLine", 0xEAA0..=0xEAA8),
        ("glissandoWavy", 0xEAAF..=0xEAB5),
    ] {
        let glyphs: Vec<_> = page
            .glyphs
            .iter()
            .filter(|g| waves.contains(&(g.ch as u32)))
            .cloned()
            .collect();
        let Some(sp) = glyphs.first().map(|g| g.size / 4.0) else {
            continue;
        };
        let only = transcribr_vector::VectorPage {
            glyphs,
            ..Default::default()
        };
        for row in transcribr_vector::wavy_lines(&only, sp) {
            // The ink of the pieces along it.
            let along = kurbo::Line::new(row.from, row.to);
            let ink = only
                .glyphs
                .iter()
                .filter(|g| {
                    let p = kurbo::Point::new(g.x, g.y);
                    let (d, len) = (along.p1 - along.p0, along.p0.distance(along.p1));
                    let t = (p - along.p0).dot(d) / (len * len).max(0.01);
                    (-0.02..1.0).contains(&t) && p.distance(along.p0 + d * t) < 0.3 * sp
                })
                .filter_map(|g| g.bounds)
                .reduce(|a, b| a.union(b));
            if let Some(ink) = ink {
                out.push((class, boxed(ink, 0.0)));
            }
        }
    }

    let labelled = |class: &str, b: [f32; 4]| {
        labels
            .iter()
            .flat_map(|l| &l.symbols)
            .filter(|s| s.class == class)
            .any(|s| s.bbox.iter().zip(b).all(|(p, q)| (p - q).abs() < 5.0))
    };
    let curves = page
        .fills
        .iter()
        .filter(|f| f.stroked && f.curved)
        .filter_map(|f| {
            let by_x = |a: &&kurbo::Point, b: &&kurbo::Point| a.x.total_cmp(&b.x);
            let (from, to) = (f.points.iter().min_by(by_x)?, f.points.iter().max_by(by_x)?);
            Some((*from, *to, f.bounds, 0.0))
        });
    let straight = page
        .lines
        .iter()
        .filter(|l| !l.is_vertical() && !l.is_horizontal())
        .map(|l| {
            let (a, b) = (kurbo::Point::new(l.x0, l.y0), kurbo::Point::new(l.x1, l.y1));
            let (from, to) = if a.x <= b.x { (a, b) } else { (b, a) };
            (from, to, kurbo::Rect::from_points(a, b), l.width / 2.0)
        });
    for (from, to, bounds, pad) in curves.chain(straight) {
        let b = boxed(bounds, pad);
        if labelled("ChordLine", b) {
            out.push((slide(to.y < from.y, false), b));
        } else if labelled("GlissandoSegment", b) {
            out.push(("glissando", b));
        }
    }
    out
}

/// What the text box `b` (image pixels; `k` from PDF points) says, from
/// the PDF's glyphs in it, with music-font signs as the characters they
/// stand for. `None` if it isn't one line, or has a sign with none.
fn text_in(page: &transcribr_vector::VectorPage, b: [f32; 4], k: f64) -> Option<String> {
    let [x0, y0, x1, y1] = b.map(|v| v as f64 / k);
    let mut glyphs: Vec<&transcribr_vector::Glyph> = page
        .glyphs
        .iter()
        .filter(|g| {
            let middle = g.x + g.width.unwrap_or(0.5 * g.size) / 2.0;
            let height = g.bounds.map_or(g.y - 0.3 * g.size, |r| (r.y0 + r.y1) / 2.0);
            (x0..=x1).contains(&middle) && (y0..=y1).contains(&height)
        })
        .collect();
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Drawn twice for boldness.
    glyphs.dedup_by(|a, b| a.ch == b.ch && (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5);
    let ink: Vec<_> = glyphs.iter().filter(|g| !g.ch.is_whitespace()).collect();
    let size = ink.iter().map(|g| g.size).fold(0.0, f64::max);
    let low = ink.iter().map(|g| g.y).fold(f64::NEG_INFINITY, f64::max);
    let high = ink.iter().map(|g| g.y).fold(f64::INFINITY, f64::min);
    // A chord symbol's raised parts are on its line; a second line isn't.
    if ink.is_empty() || low - high > 0.8 * size {
        return None;
    }
    let mut text = String::new();
    let mut end = f64::NEG_INFINITY;
    for g in glyphs {
        let gap = g.x - end > 0.25 * g.size;
        if (g.ch.is_whitespace() || gap) && !text.is_empty() && !text.ends_with(' ') {
            text.push(' ');
        }
        if !g.ch.is_whitespace() {
            text.push(sign(g.ch)?);
            end = g.x + g.width.unwrap_or(0.5 * g.size);
        }
    }
    Some(text.trim_end().to_string())
}

/// The character a glyph stands for: itself, or for a music-font sign in
/// text (a chord symbol's accidentals, a tempo mark's note) a Unicode one.
fn sign(ch: char) -> Option<char> {
    if !('\u{E000}'..='\u{F8FF}').contains(&ch) {
        return Some(ch);
    }
    Some(match ch as u32 {
        0xE260 | 0xED60 => '♭',
        0xE261 | 0xED61 => '♮',
        0xE262 | 0xED62 => '♯',
        0xE263 => '𝄪',
        0xE264 => '𝄫',
        0xE870 => '°',
        0xE871 => 'ø',
        0xE872 => '+',
        0xE873 => '△',
        0xE874 => '-',
        0xE875 | 0xE879 => '(',
        0xE876 | 0xE87A => ')',
        0xE877 | 0xE87B => '[',
        0xE878 | 0xE87C => ']',
        0xE87D | 0xE87E => '/',
        0xECA2 | 0xE1D2 => '𝅝',
        0xECA3 | 0xECA4 | 0xE1D3 | 0xE1D4 => '𝅗',
        0xECA5 | 0xECA6 | 0xE1D5 | 0xE1D6 => '♩',
        0xECA7 | 0xECA8 | 0xE1D7 | 0xE1D8 => '♪',
        0xECA9 | 0xECAA | 0xE1D9 | 0xE1DA => '𝅘',
        0xECB7 | 0xE1E7 => '.',
        _ => return None,
    })
}

/// Text comes in pieces (a chord symbol's root, its quality, its
/// alteration); pieces of the same class that touch on one line become
/// one box.
fn merge_words(mut pieces: Vec<(u16, [f32; 4])>) -> Vec<(u16, [f32; 4])> {
    pieces.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    let mut merged: Vec<(u16, [f32; 4])> = Vec::new();
    for (c, b) in pieces {
        let joins = |m: &(u16, [f32; 4])| {
            let a = m.1;
            let height = (a[3] - a[1]).min(b[3] - b[1]);
            let overlap = a[3].min(b[3]) - a[1].max(b[1]);
            m.0 == c && overlap > 0.5 * height && b[0] <= a[2] + 0.3 * height
        };
        match merged.iter_mut().rev().find(|m| joins(m)) {
            Some(m) => {
                m.1 = [
                    m.1[0].min(b[0]),
                    m.1[1].min(b[1]),
                    m.1[2].max(b[2]),
                    m.1[3].max(b[3]),
                ];
            }
            None => merged.push((c, b)),
        }
    }
    merged
}

/// Whether most of the labelled notes sit on a notehead the PDF draws.
fn lines_up(labels: &PageLabels, heads: &[(f64, f64)]) -> bool {
    let notes: Vec<[f32; 4]> = labels
        .symbols
        .iter()
        .filter(|s| s.class == "Note")
        .map(|s| s.bbox)
        .collect();
    if notes.len() < 5 {
        return true;
    }
    let near = notes
        .iter()
        .filter(|b| {
            let (cx, cy) = (((b[0] + b[2]) / 2.0) as f64, ((b[1] + b[3]) / 2.0) as f64);
            heads
                .iter()
                .any(|&(x, y)| (x - cx).abs() < 4.0 && (y - cy).abs() < 4.0)
        })
        .count();
    near * 10 >= notes.len() * 9
}

fn class_id(class: &str) -> u16 {
    CLASSES.iter().position(|c| *c == class).unwrap() as u16
}

/// Where a box of the clean page lands in its degraded copy: scaled to
/// the copy's size, then turned clockwise about its centre as
/// [`crate::degrade::degrade`] does, and boxed again.
pub fn degrade_box(b: [f32; 4], from: (u32, u32), to: (u32, u32), p: &DegradeParams) -> [f32; 4] {
    let (sx, sy) = (to.0 as f32 / from.0 as f32, to.1 as f32 / from.1 as f32);
    let (cx, cy) = (to.0 as f32 / 2.0, to.1 as f32 / 2.0);
    let (sin, cos) = (p.rotate_deg as f32).to_radians().sin_cos();
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])] {
        let (dx, dy) = (x * sx - cx, y * sy - cy);
        let (x, y) = (cx + cos * dx - sin * dy, cy + sin * dx + cos * dy);
        r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_symbol_s_pieces_make_one_box() {
        let merged = merge_words(vec![
            (1, [130.0, 0.0, 150.0, 20.0]),
            (1, [100.0, 0.0, 120.0, 30.0]),
            (1, [120.0, 0.0, 132.0, 12.0]),
            (1, [300.0, 0.0, 320.0, 30.0]),
            (2, [150.0, 0.0, 160.0, 30.0]),
        ]);
        assert_eq!(
            merged,
            [
                (1, [100.0, 0.0, 150.0, 30.0]),
                (2, [150.0, 0.0, 160.0, 30.0]),
                (1, [300.0, 0.0, 320.0, 30.0]),
            ]
        );
    }

    #[test]
    fn every_class_is_listed() {
        for c in 0xE000..0xF000 {
            if let Some(class) = char::from_u32(c).and_then(glyph_class) {
                class_id(class);
            }
        }
        for class in ["Stem", "Harmony", "Tempo", "Tuplet"] {
            class_id(label_class(class).unwrap());
        }
    }
}
