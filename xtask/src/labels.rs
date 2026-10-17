//! `cargo xtask labels`: symbol-level ground truth from MuseScore's SVG export.
//!
//! Every element MuseScore draws carries its type as a class (`Note`, `Rest`, `Clef`,
//! `KeySig`, `TimeSig`, `BarLine`, `StaffLines`, `Beam`, …). This turns each
//! `page-N.svg.gz` into `page-N.labels.json`: one bounding box per element, in pixel
//! coordinates of the matching `page-N.png`.

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub struct Args {
    /// Corpus directory [default: <workspace>/corpus]
    #[arg(long)]
    root: Option<PathBuf>,
    /// Rebuild label files even if they are newer than their SVG
    #[arg(long)]
    force: bool,
    /// Also draw the boxes onto the page PNGs of units whose id contains this text,
    /// as `page-N.labels.png` (for checking the alignment by eye)
    #[arg(long, value_name = "UNIT")]
    overlay: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct PageLabels {
    /// Size of the page PNG the boxes refer to.
    pub width: u32,
    pub height: u32,
    pub symbols: Vec<Symbol>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Symbol {
    /// MuseScore's element type, e.g. `Note`, `Rest`, `Clef`.
    pub class: String,
    /// `[x0, y0, x1, y1]` in PNG pixels.
    pub bbox: [f32; 4],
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
    let svgs: Vec<PathBuf> = walkdir::WalkDir::new(&scores)
        .into_iter()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("page-") && n.ends_with(".svg.gz"))
        })
        .collect();

    let results: Vec<(PathBuf, Result<Option<PageLabels>>)> = svgs
        .par_iter()
        .map(|svg| (svg.clone(), process(svg, &args)))
        .collect();

    let (mut written, mut fresh, mut failed) = (0, 0, 0);
    let mut per_class: BTreeMap<String, usize> = BTreeMap::new();
    for (svg, result) in &results {
        match result {
            Ok(Some(labels)) => {
                written += 1;
                for s in &labels.symbols {
                    *per_class.entry(s.class.clone()).or_default() += 1;
                }
            }
            Ok(None) => fresh += 1,
            Err(e) => {
                failed += 1;
                eprintln!("{}: {e:#}", svg.display());
            }
        }
    }
    println!("{written} pages labelled, {fresh} already up to date, {failed} failed");
    if !per_class.is_empty() {
        println!("\nsymbols in the pages labelled now:");
        let mut by_count: Vec<_> = per_class.into_iter().collect();
        by_count.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (class, n) in by_count {
            println!("  {n:>8}  {class}");
        }
    }
    if failed > 0 {
        bail!("{failed} page(s) failed");
    }
    Ok(())
}

/// Writes the labels for one page; `None` if they were already up to date.
fn process(svg: &Path, args: &Args) -> Result<Option<PageLabels>> {
    let stem = svg
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".svg.gz"))
        .context("unexpected file name")?;
    let dir = svg.parent().context("no parent dir")?;
    let png = dir.join(format!("{stem}.png"));
    let out = dir.join(format!("{stem}.labels.json"));
    let overlay = args
        .overlay
        .as_ref()
        .is_some_and(|u| dir.to_string_lossy().contains(u.as_str()));

    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if !args.force && !overlay && modified(&out) >= modified(svg) && modified(&out).is_some() {
        return Ok(None);
    }

    let (width, height) =
        image::image_dimensions(&png).with_context(|| format!("reading {}", png.display()))?;
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(svg)?).read_to_string(&mut text)?;
    let labels = labels_from_svg(&text, width, height)?;
    std::fs::write(&out, serde_json::to_vec(&labels)?)?;
    if overlay {
        draw_overlay(&png, &labels, &dir.join(format!("{stem}.labels.png")))?;
    }
    Ok(Some(labels))
}

pub fn labels_from_svg(svg: &str, width: u32, height: u32) -> Result<PageLabels> {
    let doc = roxmltree::Document::parse(svg)?;
    let root = doc.root_element();
    let view_box: Vec<f64> = root
        .attribute("viewBox")
        .context("no viewBox")?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let [vx, vy, vw, vh] = view_box[..] else {
        bail!("viewBox should have four numbers");
    };
    let (sx, sy) = (width as f64 / vw, height as f64 / vh);
    if (sx / sy - 1.0).abs() > 0.01 {
        bail!("PNG {width}x{height} doesn't have the SVG's aspect ratio {vw}x{vh}");
    }

    let mut symbols = Vec::new();
    for node in root.descendants().filter(|n| n.is_element()) {
        let Some(class) = node.attribute("class").filter(|c| !c.is_empty()) else {
            continue;
        };
        let points = match node.tag_name().name() {
            "path" => path_points(node.attribute("d").unwrap_or(""))?,
            "polyline" | "polygon" => number_pairs(node.attribute("points").unwrap_or(""))?,
            _ => continue,
        };
        let matrix = match node.attribute("transform") {
            Some(t) => parse_matrix(t)?,
            None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        };
        let Some(mut bbox) = bounds(points.iter().map(|&p| apply(&matrix, p))) else {
            continue;
        };
        if node.attribute("stroke").is_some_and(|s| s != "none") {
            let scale = (matrix[0] * matrix[3] - matrix[1] * matrix[2]).abs().sqrt();
            let half = node
                .attribute("stroke-width")
                .and_then(|w| w.parse::<f64>().ok())
                .unwrap_or(1.0)
                * scale
                / 2.0;
            bbox = [
                bbox[0] - half,
                bbox[1] - half,
                bbox[2] + half,
                bbox[3] + half,
            ];
        }
        symbols.push(Symbol {
            class: class.to_string(),
            bbox: [
                ((bbox[0] - vx) * sx) as f32,
                ((bbox[1] - vy) * sy) as f32,
                ((bbox[2] - vx) * sx) as f32,
                ((bbox[3] - vy) * sy) as f32,
            ],
        });
    }
    Ok(PageLabels {
        width,
        height,
        symbols,
    })
}

type Point = (f64, f64);

fn number_pairs(s: &str) -> Result<Vec<Point>> {
    let nums: Vec<f64> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    if !nums.len().is_multiple_of(2) {
        bail!("odd number of coordinates in {s:?}");
    }
    Ok(nums.chunks(2).map(|c| (c[0], c[1])).collect())
}

/// The end and control points of a path (absolute commands, which is all MuseScore
/// writes). A cubic curve lies inside the hull of its control points, so their bounds
/// contain the curve; for glyph outlines they're within a pixel or so of tight.
fn path_points(d: &str) -> Result<Vec<Point>> {
    let mut points = Vec::new();
    let mut current = (0.0, 0.0);
    let mut command = ' ';
    let mut nums: Vec<f64> = Vec::new();

    let mut flush = |command: char, nums: &mut Vec<f64>, current: &mut Point| -> Result<()> {
        match command {
            'M' | 'L' | 'C' | 'Q' | 'T' | 'S' => {
                if !nums.len().is_multiple_of(2) {
                    bail!("odd coordinate count for {command}");
                }
                for c in nums.chunks(2) {
                    *current = (c[0], c[1]);
                    points.push(*current);
                }
            }
            'H' => {
                for &x in nums.iter() {
                    *current = (x, current.1);
                    points.push(*current);
                }
            }
            'V' => {
                for &y in nums.iter() {
                    *current = (current.0, y);
                    points.push(*current);
                }
            }
            'Z' | 'z' | ' ' => {}
            other => bail!("unsupported path command {other:?}"),
        }
        nums.clear();
        Ok(())
    };

    let mut token = String::new();
    for ch in d.chars().chain(std::iter::once(' ')) {
        let starts_number = ch == '-' && !token.is_empty() && !token.ends_with(['e', 'E']);
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if !token.is_empty() {
                nums.push(token.parse()?);
                token.clear();
            }
            flush(command, &mut nums, &mut current)?;
            command = ch;
        } else if ch == ',' || ch.is_whitespace() || starts_number {
            if !token.is_empty() {
                nums.push(token.parse()?);
                token.clear();
            }
            if starts_number {
                token.push(ch);
            }
        } else {
            token.push(ch);
        }
    }
    flush(command, &mut nums, &mut current)?;
    Ok(points)
}

fn parse_matrix(t: &str) -> Result<[f64; 6]> {
    let inner = t
        .trim()
        .strip_prefix("matrix(")
        .and_then(|s| s.strip_suffix(')'))
        .with_context(|| format!("unsupported transform {t:?}"))?;
    let v: Vec<f64> = inner
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    v.try_into()
        .map_err(|_| anyhow::anyhow!("matrix needs six numbers: {t:?}"))
}

fn apply(m: &[f64; 6], (x, y): Point) -> Point {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn bounds(points: impl Iterator<Item = Point>) -> Option<[f64; 4]> {
    points.fold(None, |acc, (x, y)| {
        Some(match acc {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        })
    })
}

fn draw_overlay(png: &Path, labels: &PageLabels, out: &Path) -> Result<()> {
    use image::Rgb;
    let mut img = image::open(png)?.to_rgb8();
    for s in &labels.symbols {
        let color = match s.class.as_str() {
            "Note" => Rgb([220, 40, 40]),
            "Rest" | "MMRest" => Rgb([30, 130, 220]),
            "Clef" | "KeySig" | "TimeSig" => Rgb([20, 160, 60]),
            "Accidental" => Rgb([200, 120, 0]),
            "StaffLines" => continue,
            _ => Rgb([170, 170, 170]),
        };
        let [x0, y0, x1, y1] = s.bbox.map(|v| v.round() as i32);
        let rect = imageproc::rect::Rect::at(x0, y0)
            .of_size((x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32);
        imageproc::drawing::draw_hollow_rect_mut(&mut img, rect, color);
    }
    img.save(out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_musescore_style_path_points() {
        let pts = path_points("M10,20 L30,-40 C1,2 3,4 5,6 H7 V8 Z").unwrap();
        assert_eq!(
            pts,
            vec![
                (10.0, 20.0),
                (30.0, -40.0),
                (1.0, 2.0),
                (3.0, 4.0),
                (5.0, 6.0),
                (7.0, 6.0),
                (7.0, 8.0)
            ]
        );
        assert_eq!(
            path_points("M1e2,-5-6,7").unwrap(),
            vec![(100.0, -5.0), (-6.0, 7.0)]
        );
    }

    #[test]
    fn scales_transforms_and_pads_strokes() {
        let svg = r##"<svg viewBox="0 0 400 200" xmlns="http://www.w3.org/2000/svg">
            <path class="" d="M0,0 L400,0 L400,200 Z"/>
            <path class="Note" d="M100,40 C100,60 120,60 120,40"/>
            <path class="Clef" transform="matrix(2,0,0,2,10,20)" d="M0,0 L5,10"/>
            <polyline class="Stem" stroke="#000000" stroke-width="4" points="200,20 200,100"/>
            <polyline class="StaffLines" fill="none" points="0,50 400,50"/>
        </svg>"##;
        let labels = labels_from_svg(svg, 100, 50).unwrap();
        assert_eq!((labels.width, labels.height), (100, 50));
        let boxes: Vec<(&str, [f32; 4])> = labels
            .symbols
            .iter()
            .map(|s| (s.class.as_str(), s.bbox))
            .collect();
        assert_eq!(
            boxes,
            vec![
                ("Note", [25.0, 10.0, 30.0, 15.0]),
                ("Clef", [2.5, 5.0, 5.0, 10.0]),
                ("Stem", [49.5, 4.5, 50.5, 25.5]),
                ("StaffLines", [0.0, 12.5, 100.0, 12.5]),
            ]
        );
    }

    #[test]
    fn rejects_mismatched_png_size() {
        let svg = r#"<svg viewBox="0 0 400 200" xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(labels_from_svg(svg, 100, 100).is_err());
    }
}
