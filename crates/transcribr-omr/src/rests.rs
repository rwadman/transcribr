//! Rests (PLAN.md M4). Unlike noteheads, a rest stands alone, so it is
//! found as a shape and classified against templates, by shape and size
//! — never by size alone, which is how a block rest gets mistaken for a
//! notehead.

use image::GrayImage;

use crate::notes::has_dot;
use crate::signatures::{shapes_in, SignatureTemplates, Symbol};
use crate::staff::Staff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestKind {
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rest {
    /// Center, in image pixels.
    pub x: f64,
    pub y: f64,
    pub kind: RestKind,
    pub dotted: bool,
    /// Printed small: a cue's rest.
    pub small: bool,
}

/// Finds rests on `staff` between columns `x0` and `x1` of `clean`
/// (staff lines removed).
pub fn detect_rests(
    clean: &GrayImage,
    staff: &Staff,
    x0: u32,
    x1: u32,
    templates: &SignatureTemplates,
) -> Vec<Rest> {
    let sp = staff.staff_space;
    let y0 = (staff.top() - 2.0 * sp).max(0.0) as u32;
    let y1 = (staff.bottom() + 2.0 * sp) as u32;
    shapes_in(clean, x0, y0, x1, y1)
        .into_iter()
        .filter(|s| {
            let center = (s.y0 + s.y1) as f64 / 2.0;
            s.x0 > x0 && center >= staff.top() - 0.5 * sp && center <= staff.bottom() + 0.5 * sp
        })
        .filter_map(|shape| {
            let kind = match templates.classify(&shape, sp, Symbol::is_rest)? {
                // A whole rest hangs from the fourth line, a half rest
                // sits on the middle line.
                Symbol::RestBlock => {
                    let center = (shape.y0 + shape.y1) as f64 / 2.0;
                    let position = (staff.line_ys[4] - center) / (sp / 2.0);
                    if position >= 5.0 {
                        RestKind::Whole
                    } else {
                        RestKind::Half
                    }
                }
                Symbol::RestQuarter => RestKind::Quarter,
                Symbol::RestEighth => RestKind::Eighth,
                Symbol::Rest16th => RestKind::Sixteenth,
                Symbol::Rest32nd => RestKind::ThirtySecond,
                _ => return None,
            };
            let (x, y) = (
                (shape.x0 + shape.x1) as f64 / 2.0,
                (shape.y0 + shape.y1) as f64 / 2.0,
            );
            let ink = |px: i64, py: i64| {
                px >= 0
                    && py >= 0
                    && (px as u32) < clean.width()
                    && (py as u32) < clean.height()
                    && clean.get_pixel(px as u32, py as u32)[0] == 0
            };
            // A dotted rest's dot sits in a space by the rest's middle.
            let position = ((staff.line_ys[4] - y) / (sp / 2.0)).round() as i32;
            let position = if position % 2 == 0 {
                position + 1
            } else {
                position
            };
            let dot_y = staff.line_ys[4] - position as f64 * sp / 2.0;
            let right_edge = shape.x1 as f64 - 0.6 * sp;
            let dotted = has_dot(&ink, right_edge, dot_y, position, sp);
            Some(Rest {
                x,
                y,
                kind,
                dotted,
                small: false,
            })
        })
        .collect()
}
