//! The learned symbol detector (PLAN.md M6): a small CenterNet trained in
//! `ml/` on pages rendered from the corpus, run here with ONNX Runtime.
//! It finds noteheads, rests, clefs, accidentals, flags, dynamics and the
//! rest of the classes in `ml/`'s dataset on scanned and photographed
//! pages, where the classical detectors in `transcribr-omr` struggle.
//!
//! The model wants the page scaled so its staff lines are a fixed
//! distance apart; [`Detector::detect`] takes the page's staff space
//! (from the staff finder) and does the scaling, padding and decoding.

use std::path::Path;

mod ocr;
mod text;
pub use ocr::{Ocr, OcrLine};
pub use text::{line_end, TextReader};

use image::imageops::FilterType;
use image::GrayImage;
use ort::session::builder::AutoDevicePolicy;
use ort::session::Session;
use ort::value::Tensor;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ONNX Runtime: {0}")]
    Ort(#[from] ort::Error),
    #[error("the model file lacks or garbles its {0} metadata")]
    Metadata(&'static str),
    #[error("unexpected model output: {0}")]
    Output(String),
}

/// A symbol found on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    /// Index into [`Detector::classes`].
    pub class: usize,
    /// The model's confidence, 0..1.
    pub score: f32,
    /// The box, in pixels of the page given to [`Detector::detect`].
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Detection {
    pub fn center(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
}

/// ONNX Runtime's environment, which a process may make only once: the
/// detector's and the text reader's sessions share it.
pub(crate) fn environment() -> Result<ort::environment::Environment, Error> {
    static ENV: std::sync::Mutex<Option<ort::environment::Environment>> =
        std::sync::Mutex::new(None);
    let mut env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    if env.is_none() {
        *env = Some(ort::environment::init().with_name("transcribr").build()?);
    }
    Ok(env.clone().expect("made above"))
}

pub struct Detector {
    session: Session,
    classes: Vec<String>,
    stride: usize,
    staff_space: f32,
}

impl Detector {
    /// Loads a model written by `ml/export.py`.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let env = environment()?;
        // On the CPU: ONNX Runtime's default picks the most efficient
        // device, Core ML on a Mac, which compiles the model into the temp
        // folder on every load and leaves it there (about 20 MB a run).
        let session = Session::builder(&env)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(ort::Error::from)?
            .commit_from_file(path)?;
        let meta = session.metadata()?;
        let classes: Vec<String> = meta
            .custom("classes")
            .and_then(|s| serde_json::from_str(&s).ok())
            .ok_or(Error::Metadata("classes"))?;
        let stride = meta
            .custom("stride")
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Metadata("stride"))?;
        let staff_space = meta
            .custom("staff_space")
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Metadata("staff_space"))?;
        drop(meta);
        Ok(Detector {
            session,
            classes,
            stride,
            staff_space,
        })
    }

    /// The class names, as in `ml/`'s dataset (`noteheadBlack`, `rest8th`, …).
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    pub fn class(&self, name: &str) -> Option<usize> {
        self.classes.iter().position(|c| c == name)
    }

    /// The symbols on `page` (dark ink on light paper) whose staff lines
    /// are `staff_space` pixels apart, scored at least `threshold`.
    pub fn detect(
        &mut self,
        page: &GrayImage,
        staff_space: f32,
        threshold: f32,
    ) -> Result<Vec<Detection>, Error> {
        let scale = self.staff_space / staff_space;
        let (w, h) = (
            ((page.width() as f32 * scale).round() as u32).max(1),
            ((page.height() as f32 * scale).round() as u32).max(1),
        );
        let scaled = image::imageops::resize(page, w, h, FilterType::Triangle);
        let pad = |n: u32| n.div_ceil(32) as usize * 32;
        let (pw, ph) = (pad(w), pad(h));
        let mut data = vec![255.0f32; pw * ph];
        for (x, y, p) in scaled.enumerate_pixels() {
            data[y as usize * pw + x as usize] = p.0[0] as f32;
        }
        let input = Tensor::from_array(([1usize, 1, ph, pw], data.into_boxed_slice()))?;
        let outputs = self.session.run(ort::inputs!["image" => input])?;
        let (heat_shape, heat) = outputs["heat"].try_extract_tensor::<f32>()?;
        let (_, boxes) = outputs["boxes"].try_extract_tensor::<f32>()?;
        let [_, classes, gh, gw] = heat_shape[..] else {
            return Err(Error::Output(format!("heat has shape {heat_shape:?}")));
        };
        let (classes, gh, gw) = (classes as usize, gh as usize, gw as usize);
        if classes != self.classes.len() || boxes.len() != 4 * gh * gw {
            return Err(Error::Output("sizes disagree".into()));
        }
        Ok(decode(
            heat,
            boxes,
            (classes, gh, gw),
            self.stride as f32,
            threshold,
            1.0 / scale,
            (page.width() as f32, page.height() as f32),
        ))
    }
}

/// The distance between staff lines on `page`, from its columns: the
/// most common length of a dark run (a staff line) plus the light run
/// after it (the space to the next line). Doesn't need the staves to be
/// found first, so it works on pages the staff finder gives up on.
pub fn staff_space(page: &GrayImage) -> Option<f32> {
    let dark = otsu(page);
    let (w, h) = page.dimensions();
    let mut counts = vec![0u32; (h as usize / 4).max(2)];
    for x in (0..w).step_by(2) {
        let mut runs: Vec<(bool, u32)> = Vec::new();
        for y in 0..h {
            let ink = page.get_pixel(x, y).0[0] <= dark;
            match runs.last_mut() {
                Some((i, n)) if *i == ink => *n += 1,
                _ => runs.push((ink, 1)),
            }
        }
        for pair in runs.windows(2) {
            if let [(true, line), (false, space)] = pair {
                // Staff lines are thin next to the gaps between them.
                let d = (line + space) as usize;
                if *line * 2 < *space && d < counts.len() {
                    counts[d] += 1;
                }
            }
        }
    }
    let (best, n) = counts.iter().enumerate().skip(4).max_by_key(|c| *c.1)?;
    if *n == 0 {
        return None;
    }
    // The mean around the peak, for sub-pixel precision.
    let around = (best - 1)..=(best + 1).min(counts.len() - 1);
    let total: u32 = around.clone().map(|d| counts[d]).sum();
    let sum: u32 = around.map(|d| d as u32 * counts[d]).sum();
    Some(sum as f32 / total as f32)
}

/// The gray level that best splits ink from paper (Otsu's method).
fn otsu(page: &GrayImage) -> u8 {
    let mut hist = [0u64; 256];
    for p in page.pixels() {
        hist[p.0[0] as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let sum: f64 = hist
        .iter()
        .enumerate()
        .map(|(i, &n)| i as f64 * n as f64)
        .sum();
    let (mut below, mut sum_below, mut best, mut best_var) = (0u64, 0f64, 0u8, 0f64);
    for (t, &n) in hist.iter().enumerate() {
        below += n;
        sum_below += t as f64 * n as f64;
        let above = total - below;
        if below == 0 || above == 0 {
            continue;
        }
        let (m0, m1) = (sum_below / below as f64, (sum - sum_below) / above as f64);
        let var = below as f64 * above as f64 * (m0 - m1).powi(2);
        if var > best_var {
            best_var = var;
            best = t as u8;
        }
    }
    best
}

/// The boxes at the heatmap's peaks (the model already zeroes all but
/// local maxima), in page pixels: `back` undoes the scaling to the
/// model's staff space.
fn decode(
    heat: &[f32],
    boxes: &[f32],
    (classes, gh, gw): (usize, usize, usize),
    stride: f32,
    threshold: f32,
    back: f32,
    (pw, ph): (f32, f32),
) -> Vec<Detection> {
    let cells = gh * gw;
    let mut out = Vec::new();
    for c in 0..classes {
        for (i, &score) in heat[c * cells..(c + 1) * cells].iter().enumerate() {
            if score < threshold {
                continue;
            }
            let (y, x) = (i / gw, i % gw);
            let w = boxes[i].exp() * stride;
            let h = boxes[cells + i].exp() * stride;
            let cx = (x as f32 + boxes[2 * cells + i]) * stride;
            let cy = (y as f32 + boxes[3 * cells + i]) * stride;
            let d = Detection {
                class: c,
                score,
                x0: (cx - w / 2.0) * back,
                y0: (cy - h / 2.0) * back,
                x1: (cx + w / 2.0) * back,
                y1: (cy + h / 2.0) * back,
            };
            // Peaks in the padding.
            let (x, y) = d.center();
            if x < pw && y < ph {
                out.push(d);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staff_space_is_read_from_the_lines() {
        // Two staves of 2 px lines 13 px apart, on gray noise-free paper.
        let page = GrayImage::from_fn(200, 300, |_, y| {
            let on_line = [40, 180]
                .iter()
                .any(|&top| y >= top && y < top + 4 * 13 + 2 && (y - top) % 13 < 2);
            image::Luma([if on_line { 30 } else { 220 }])
        });
        let sp = staff_space(&page).unwrap();
        assert!((sp - 13.0).abs() < 0.5, "{sp}");
    }

    #[test]
    fn a_peak_becomes_a_box_in_page_pixels() {
        // 2 classes on a 2×3 grid; class 1 peaks at row 1, column 2.
        let (gh, gw) = (2, 3);
        let mut heat = vec![0.0; 2 * gh * gw];
        heat[gh * gw + gw + 2] = 0.9;
        heat[1] = 0.1;
        let mut boxes = vec![0.0; 4 * gh * gw];
        let i = gw + 2;
        boxes[i] = 2f32.ln(); // 2 cells wide
        boxes[gh * gw + i] = 1f32.ln(); // 1 cell high
        boxes[2 * gh * gw + i] = 0.5;
        boxes[3 * gh * gw + i] = 0.25;
        let found = decode(&heat, &boxes, (2, gh, gw), 4.0, 0.3, 2.0, (100.0, 100.0));
        assert_eq!(
            found,
            [Detection {
                class: 1,
                score: 0.9,
                // centre (2.5, 1.25) cells = (10, 5) model pixels = (20, 10) page pixels
                x0: 12.0,
                y0: 6.0,
                x1: 28.0,
                y1: 14.0,
            }]
        );
    }
}
