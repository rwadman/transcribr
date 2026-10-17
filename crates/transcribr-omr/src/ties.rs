//! Ties (PLAN.md M5): thin, flat arcs from one notehead to the next one
//! at the same staff position. An arc that runs into the barline instead
//! continues in the next measure; whether the note it lands on matches
//! is the sanitizer's call.

use image::GrayImage;

use crate::notes::Head;
use crate::signatures::{shapes_in, Shape};
use crate::staff::Staff;

/// How far (in staff spaces) an arc's end may be from the center of the
/// notehead it belongs to, along and across.
const END_ALONG: f64 = 1.6;
const END_ACROSS: f64 = 1.4;

/// Sets `tied` on each head in `heads` (one staff's heads between columns
/// `x0` and `x1`, the measure's barlines) that a tie arc leaves.
pub fn attach_ties(clean: &GrayImage, staff: &Staff, heads: &mut [Head], x0: u32, x1: u32) {
    if heads.is_empty() || x1 <= x0 + 2 {
        return;
    }
    let sp = staff.staff_space;
    let y0 = (staff.top() - 4.0 * sp).max(0.0) as u32;
    let y1 = (staff.bottom() + 4.0 * sp) as u32;
    // Inside the barlines, so an arc crossing one isn't joined to it.
    let (left, right) = (x0 + 1, x1 - 1);
    let local = without_heads(clean, staff, heads, left, y0, right, y1);
    for shape in shapes_in(&local, 0, 0, local.width(), local.height()) {
        let pixels = shape.pixels.iter().map(|&(x, y)| (x + left, y + y0));
        let Some(shape) = Shape::from_pixels(pixels.collect()) else {
            continue;
        };
        let Some(arc) = Arc::of(&shape, sp) else {
            continue;
        };
        let near = |h: &Head, x: f64, y: f64| {
            let along = (h.x - x).abs() / sp;
            let across = (h.y - y).abs() / sp;
            (along <= END_ALONG && across <= END_ACROSS).then_some(along + across)
        };
        let from = heads
            .iter()
            .enumerate()
            .filter(|(_, h)| h.x < arc.x0 + 0.5 * sp)
            .filter_map(|(i, h)| near(h, arc.x0, arc.y0).map(|d| (i, d)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let Some(from) = from else {
            continue;
        };
        let position = heads[from].position;
        let lands = heads.iter().any(|h| {
            h.position == position && h.x > arc.x1 - 0.5 * sp && near(h, arc.x1, arc.y1).is_some()
        });
        // Into the barline, with nothing after it: on to the next
        // measure.
        // (Cut there, it may be only the first half of the arc: rising or
        // falling is enough.)
        let leaves = shape.x1 + 2 >= right
            && !heads.iter().any(|h| h.x > arc.x1)
            && (arc.curved || arc.rise >= 0.15 * sp);
        if (lands && arc.curved) || leaves {
            heads[from].tied = true;
        }
    }
}

/// The ink between columns `x0..=x1` and rows `y0..=y1` (as an image of
/// its own, from (0, 0)) with each notehead and its ledger lines wiped
/// out, so an arc that touches either stands alone.
fn without_heads(
    clean: &GrayImage,
    staff: &Staff,
    heads: &[Head],
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> GrayImage {
    let x1 = x1.min(clean.width().saturating_sub(1));
    let y1 = y1.min(clean.height().saturating_sub(1));
    let mut local = image::imageops::crop_imm(clean, x0, y0, x1 + 1 - x0, y1 + 1 - y0).to_image();
    let sp = staff.staff_space;
    let mut wipe = |x: f64, y: f64| {
        let (x, y) = (x - x0 as f64, y - y0 as f64);
        if x >= 0.0 && y >= 0.0 && (x as u32) < local.width() && (y as u32) < local.height() {
            local.put_pixel(x as u32, y as u32, image::Luma([255]));
        }
    };
    for head in heads {
        let (rx, ry) = (0.75 * sp, 0.6 * sp);
        for dy in -(ry as i32)..=(ry as i32) {
            for dx in -(rx as i32)..=(rx as i32) {
                let (fx, fy) = (dx as f64 / rx, dy as f64 / ry);
                if fx * fx + fy * fy <= 1.0 {
                    wipe(head.x + dx as f64, head.y + dy as f64);
                }
            }
        }
        // Ledger lines, from the staff out to the head.
        let ledgers: Vec<f64> = if head.position < -1 {
            (1..=(-head.position / 2))
                .map(|k| staff.line_ys[4] + k as f64 * sp)
                .collect()
        } else if head.position > 9 {
            (1..=((head.position - 8) / 2))
                .map(|k| staff.line_ys[0] - k as f64 * sp)
                .collect()
        } else {
            Vec::new()
        };
        let band = (0.12 * sp).max(1.0) as i32;
        for y in ledgers {
            for dy in -band..=band {
                for dx in -(sp as i32)..=(sp as i32) {
                    wipe(head.x + dx as f64, y + dy as f64);
                }
            }
        }
    }
    local
}

/// A shape that could be a tie: its ends (x, center y), whether its
/// middle bulges away from the line between them (a leftover staff or
/// ledger line, or a hairpin, doesn't), and how far one end is above the
/// other.
struct Arc {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    curved: bool,
    rise: f64,
}

impl Arc {
    fn of(shape: &Shape, sp: f64) -> Option<Arc> {
        let w = (shape.x1 - shape.x0 + 1) as f64;
        let h = (shape.y1 - shape.y0 + 1) as f64;
        if w < 0.8 * sp || h < 0.2 * sp || h > 1.3 * sp || h > 0.5 * w + 0.2 * sp {
            return None;
        }
        // Thin: a beam, a hairpin's pair of lines or a dynamic is
        // thicker on average.
        if shape.pixels.len() as f64 / w > 0.35 * sp {
            return None;
        }
        // Each column's ink: one thin run (a tie never doubles back).
        let width = (shape.x1 - shape.x0 + 1) as usize;
        let mut lo = vec![u32::MAX; width];
        let mut hi = vec![0u32; width];
        for &(x, y) in &shape.pixels {
            let c = (x - shape.x0) as usize;
            lo[c] = lo[c].min(y);
            hi[c] = hi[c].max(y);
        }
        if (0..width).any(|c| lo[c] == u32::MAX || (hi[c] - lo[c]) as f64 > 0.45 * sp) {
            return None;
        }
        let center: Vec<f64> = (0..width).map(|c| (lo[c] + hi[c]) as f64 / 2.0).collect();
        let (first, last) = (center[0], center[width - 1]);
        let bulge = (0..width)
            .map(|c| {
                let t = c as f64 / (width - 1).max(1) as f64;
                center[c] - (first + t * (last - first))
            })
            .fold(0.0f64, |m, d| if d.abs() > m.abs() { d } else { m });
        Some(Arc {
            x0: shape.x0 as f64,
            y0: first,
            x1: shape.x1 as f64,
            y1: last,
            curved: bulge.abs() >= 0.12 * sp,
            rise: (last - first).abs(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SP: f64 = 20.0;

    /// A band `thickness` pixels thick along `y(x)` for x in 0..`width`.
    fn band(width: u32, thickness: u32, y: impl Fn(f64) -> f64) -> Shape {
        let pixels = (0..width)
            .flat_map(|x| {
                let top = y(x as f64).round() as u32;
                (top..top + thickness).map(move |yy| (x + 100, yy))
            })
            .collect();
        Shape::from_pixels(pixels).unwrap()
    }

    #[test]
    fn a_flat_curve_is_a_tie() {
        // Two staff spaces long, bulging 0.4 sp in the middle.
        let tie = band(40, 3, |x| 50.0 + 8.0 * (1.0 - ((x - 20.0) / 20.0).powi(2)));
        let arc = Arc::of(&tie, SP).unwrap();
        assert!(arc.curved);
        assert!(arc.rise < 0.1 * SP);
    }

    #[test]
    fn a_straight_line_is_not_curved() {
        let line = band(60, 3, |x| 50.0 + 0.2 * x);
        assert!(Arc::of(&line, SP).is_none_or(|a| !a.curved));
    }

    #[test]
    fn a_beam_is_too_thick() {
        let beam = band(60, 10, |x| 50.0 + 0.1 * x);
        assert!(Arc::of(&beam, SP).is_none());
    }
}
