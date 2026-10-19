//! `cargo xtask detect`: symbol-level accuracy of the detectors against
//! the corpus labels (`cargo xtask labels`), page by page. Much faster
//! than `eval` and answers a narrower question: were the noteheads
//! found where MuseScore drew them?

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use image::{Rgb, RgbImage};
use imageproc::drawing::draw_hollow_rect_mut;
use imageproc::rect::Rect;
use rayon::prelude::*;

use crate::labels::PageLabels;

#[derive(clap::Args)]
pub struct Args {
    /// Corpus directory [default: <workspace>/corpus]
    #[arg(long)]
    root: Option<PathBuf>,
    /// Only pages of units whose path contains this text
    #[arg(long)]
    unit: Option<String>,
    /// How many pages to check (spread evenly over the corpus)
    #[arg(long, default_value_t = 40)]
    pages: usize,
    /// Write `<page>.detect.png` overlays here: green found, red found
    /// but not there, blue missed
    #[arg(long)]
    overlay: Option<PathBuf>,
    /// Find the symbols with this learned detector (from `ml/export.py`)
    /// instead of the classical detectors
    #[arg(long)]
    model: Option<PathBuf>,
    /// Check the scan-like `page-N.degraded.jpg` copies instead of the clean
    /// renders
    #[arg(long)]
    degraded: bool,
    /// Only units in this split of the detector's dataset (`train`, `val`
    /// or `test`; see `cargo xtask dataset`)
    #[arg(long)]
    split: Option<String>,
}

#[derive(Default, Clone, Copy)]
struct Tally {
    found: usize,
    extra: usize,
    missed: usize,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        self.found += o.found;
        self.extra += o.extra;
        self.missed += o.missed;
    }
}

pub fn run(args: Args) -> Result<()> {
    let root = args.root.clone().unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("corpus")
    });
    let mut pages: Vec<(PathBuf, PathBuf)> = walkdir::WalkDir::new(root.join("scores"))
        .into_iter()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.to_string_lossy().ends_with(".labels.json"))
        .filter(|p| !p.to_string_lossy().contains("variants"))
        .filter(|p| {
            args.unit
                .as_ref()
                .is_none_or(|u| p.to_string_lossy().contains(u.as_str()))
        })
        .filter(|p| {
            args.split.as_ref().is_none_or(|want| {
                p.parent()
                    .and_then(|d| crate::dataset::split_of(d).ok())
                    .is_some_and(|(split, _)| split == *want)
            })
        })
        .filter_map(|labels| {
            let png = PathBuf::from(labels.to_string_lossy().replace(".labels.json", ".png"));
            png.exists().then_some((png, labels))
        })
        .collect();
    pages.sort();
    if pages.is_empty() {
        bail!("no labelled pages found; run `cargo xtask labels` first");
    }
    let step = (pages.len() / args.pages.max(1)).max(1);
    let chosen: Vec<_> = pages.into_iter().step_by(step).take(args.pages).collect();
    if let Some(dir) = &args.overlay {
        std::fs::create_dir_all(dir)?;
    }

    let model = match &args.model {
        Some(path) => Some(Mutex::new(
            transcribr_detector::Detector::load(path)
                .with_context(|| format!("loading {}", path.display()))?,
        )),
        None => None,
    };
    let results: Vec<Result<(Tally, Tally)>> = chosen
        .par_iter()
        .map(|(png, labels)| {
            check_page(
                png,
                labels,
                args.degraded,
                model.as_ref(),
                args.overlay.as_deref(),
            )
        })
        .collect();
    let mut heads = Tally::default();
    let mut rests = Tally::default();
    let mut worst: Vec<(usize, usize, usize, String)> = Vec::new();
    for (result, (png, _)) in results.into_iter().zip(&chosen) {
        match result {
            Ok((h, r)) => {
                heads.add(h);
                rests.add(r);
                let (missed, extra) = (h.missed + r.missed, h.extra + r.extra);
                worst.push((missed + extra, missed, extra, png.display().to_string()));
            }
            Err(e) => eprintln!("  {}: {e:#}", png.display()),
        }
    }
    worst.sort_by_key(|w| std::cmp::Reverse(w.0));
    println!("worst pages (missed, extra):");
    for (_, missed, extra, page) in worst.iter().take(8) {
        println!("  {missed:4} {extra:4}  {page}");
    }
    println!("{} pages", chosen.len());
    for (name, t) in [("noteheads", heads), ("rests", rests)] {
        let precision = t.found as f64 / (t.found + t.extra).max(1) as f64;
        let recall = t.found as f64 / (t.found + t.missed).max(1) as f64;
        println!(
            "{name}: {} found, {} extra, {} missed — precision {:.1}%, recall {:.1}%",
            t.found,
            t.extra,
            t.missed,
            100.0 * precision,
            100.0 * recall
        );
    }
    Ok(())
}

/// One kind of symbol checked against its labels.
struct Matched {
    tally: Tally,
    /// Per detection: whether it matched a label.
    used: Vec<bool>,
    missed: Vec<[f32; 4]>,
}

/// Matches detections (center and staff space) to label boxes: a label
/// counts as found if an unused detection lies within the tolerances
/// (in staff spaces) of the box's center.
fn match_labels(found: &[(f64, f64, f64)], truth: &[[f32; 4]], tx: f64, ty: f64) -> Matched {
    let mut used = vec![false; found.len()];
    let mut tally = Tally::default();
    let mut missed = Vec::new();
    for b in truth {
        let (cx, cy) = (((b[0] + b[2]) / 2.0) as f64, ((b[1] + b[3]) / 2.0) as f64);
        let hit = found.iter().enumerate().position(|(i, &(x, y, sp))| {
            !used[i] && (x - cx).abs() <= tx * sp && (y - cy).abs() <= ty * sp
        });
        match hit {
            Some(i) => {
                used[i] = true;
                tally.found += 1;
            }
            None => {
                tally.missed += 1;
                missed.push(*b);
            }
        }
    }
    tally.extra = used.iter().filter(|u| !**u).count();
    Matched {
        tally,
        used,
        missed,
    }
}

fn check_page(
    png: &Path,
    labels: &Path,
    degraded: bool,
    model: Option<&Mutex<transcribr_detector::Detector>>,
    overlay: Option<&Path>,
) -> Result<(Tally, Tally)> {
    let mut labels: PageLabels = serde_json::from_str(&std::fs::read_to_string(labels)?)
        .with_context(|| format!("reading {}", labels.display()))?;
    let png = if degraded {
        let jpg = PathBuf::from(png.to_string_lossy().replace(".png", ".degraded.jpg"));
        moved_to_degraded(&mut labels, png, &jpg)?;
        jpg
    } else {
        png.to_path_buf()
    };
    let png = png.as_path();
    // MuseScore's SVG of some big scores holds notes beyond the page.
    let (w, h) = (labels.width as f32, labels.height as f32);
    labels.symbols.retain(|s| {
        let (x, y) = ((s.bbox[0] + s.bbox[2]) / 2.0, (s.bbox[1] + s.bbox[3]) / 2.0);
        (0.0..w).contains(&x) && (0.0..h).contains(&y)
    });
    let page = transcribr_input::load_pages(png)?.remove(0);
    let binary = transcribr_input::preprocess::binarize_sauvola(&page.gray, 25, 0.2);
    let binary = transcribr_input::preprocess::denoise(&binary);
    let layout = transcribr_omr::analyze_page(&binary);

    let mut heads = Vec::new();
    let mut rests = Vec::new();
    if let Some(model) = model {
        // The model wants the page's scale; the staff finder needs a clean
        // page to give it, so read it from the run lengths.
        let sp = transcribr_detector::staff_space(&page.gray).context("no staff lines")? as f64;
        let mut model = model.lock().unwrap();
        let found = model.detect(&page.gray, sp as f32, 0.3)?;
        for d in found {
            let name = &model.classes()[d.class];
            let (x, y) = d.center();
            let at = (x as f64, y as f64, sp);
            if name.starts_with("notehead") {
                heads.push(at);
            } else if name.starts_with("rest") && name != "restMultiBar" {
                rests.push(at);
            }
        }
    }
    for system in layout.systems.iter().filter(|_| model.is_none()) {
        for measure in &system.measures {
            for (k, &staff) in system.staves.iter().enumerate() {
                let sp = layout.staves[staff].staff.staff_space;
                if let Some(found) = measure.heads.get(k) {
                    heads.extend(found.iter().map(|h| (h.x, h.y, sp)));
                }
                if let Some(found) = measure.rests.get(k) {
                    rests.extend(found.iter().map(|r| (r.x, r.y, sp)));
                }
            }
        }
    }
    let boxes = |class: &str| -> Vec<[f32; 4]> {
        labels
            .symbols
            .iter()
            .filter(|s| s.class == class)
            .map(|s| s.bbox)
            .collect()
    };
    let head_match = match_labels(&heads, &boxes("Note"), 0.6, 0.4);
    let rest_match = match_labels(&rests, &boxes("Rest"), 0.6, 0.8);

    if let Some(dir) = overlay {
        let mut image = RgbImage::from_fn(page.gray.width(), page.gray.height(), |x, y| {
            let v = page.gray.get_pixel(x, y)[0] / 2 + 128;
            Rgb([v, v, v])
        });
        let mut mark = |x: f64, y: f64, half: f64, color: Rgb<u8>| {
            let r = Rect::at((x - half) as i32, (y - half) as i32)
                .of_size((2.0 * half) as u32, (2.0 * half) as u32);
            draw_hollow_rect_mut(&mut image, r, color);
        };
        for (found, matched, size) in [(&heads, &head_match, 0.7), (&rests, &rest_match, 1.1)] {
            for (i, &(x, y, sp)) in found.iter().enumerate() {
                let color = if matched.used[i] {
                    Rgb([20, 160, 60])
                } else {
                    Rgb([230, 30, 30])
                };
                mark(x, y, size * sp, color);
            }
            for b in &matched.missed {
                mark(
                    ((b[0] + b[2]) / 2.0) as f64,
                    ((b[1] + b[3]) / 2.0) as f64,
                    16.0,
                    Rgb([30, 60, 230]),
                );
            }
        }
        let name = png
            .strip_prefix(png.ancestors().nth(3).unwrap_or(Path::new("")))
            .unwrap_or(png)
            .to_string_lossy()
            .replace('/', "__")
            .replace(".png", ".detect.png");
        image.save(dir.join(name))?;
    }
    Ok((head_match.tally, rest_match.tally))
}

/// Moves the labels of a clean page onto its degraded copy, as
/// `cargo xtask dataset` does.
fn moved_to_degraded(labels: &mut PageLabels, png: &Path, jpg: &Path) -> Result<()> {
    let dir = png.parent().context("no parent dir")?;
    let n: usize = png
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("page-"))
        .and_then(|s| s.parse().ok())
        .context("unexpected file name")?;
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("meta.json"))?)?;
    let params: Vec<crate::degrade::DegradeParams> =
        serde_json::from_value(meta["degraded"].clone())?;
    let p = params
        .iter()
        .find(|p| p.page == n)
        .context("no degraded copy of this page")?;
    let to = image::image_dimensions(jpg)?;
    let from = (labels.width, labels.height);
    for s in &mut labels.symbols {
        s.bbox = crate::dataset::degrade_box(s.bbox, from, to, p);
    }
    (labels.width, labels.height) = to;
    Ok(())
}
