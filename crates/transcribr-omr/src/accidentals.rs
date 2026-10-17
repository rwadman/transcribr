//! Accidentals in front of notes (PLAN.md M5). They are the same glyphs
//! as in key signatures, so the same templates classify them; each is
//! given to the notehead at its staff position just to its right.

use image::GrayImage;

use crate::notes::{Head, HeadKind};
use crate::signatures::{shapes_in, SignatureTemplates, Symbol};
use crate::staff::Staff;

/// Sets `accidental` on each head that has a sharp, flat or natural
/// drawn before it, between columns `x0` and `x1`.
pub fn attach_accidentals(
    clean: &GrayImage,
    staff: &Staff,
    heads: &mut Vec<Head>,
    x0: u32,
    x1: u32,
    templates: &SignatureTemplates,
) {
    let sp = staff.staff_space;
    let y0 = (staff.top() - 5.0 * sp).max(0.0) as u32;
    let y1 = (staff.bottom() + 5.0 * sp) as u32;
    for shape in shapes_in(clean, x0, y0, x1, y1) {
        let (symbol, alter) = match templates.classify(&shape, sp, |s| {
            matches!(s, Symbol::Sharp | Symbol::Flat | Symbol::Natural)
        }) {
            Some(Symbol::Sharp) => (Symbol::Sharp, 1),
            Some(Symbol::Flat) => (Symbol::Flat, -1),
            Some(Symbol::Natural) => (Symbol::Natural, 0),
            _ => continue,
        };
        let inside = |h: &Head| {
            h.x >= shape.x0 as f64
                && h.x <= shape.x1 as f64
                && h.y >= shape.y0 as f64
                && h.y <= shape.y1 as f64
        };
        // A filled or stemmed head inside the shape means it's a note,
        // not an accidental; a stemless hollow "head" inside it is the
        // hole of the sharp or natural itself.
        if heads
            .iter()
            .any(|h| inside(h) && (h.kind != HeadKind::Hollow || h.stem.is_some()))
        {
            continue;
        }
        heads.retain(|h| !inside(h));
        // The staff position it marks: a sharp's or natural's middle, a
        // flat's bowl (its stem rises above the note).
        let anchor = match symbol {
            Symbol::Flat => shape.y1 as f64 - 0.5 * sp,
            _ => (shape.y0 + shape.y1) as f64 / 2.0,
        };
        let position = ((staff.line_ys[4] - anchor) / (sp / 2.0)).round() as i32;
        // The nearest head at that position to its right; in a chord,
        // accidentals stack further left.
        let target = heads
            .iter_mut()
            .filter(|h| h.position == position && h.accidental.is_none())
            .filter(|h| {
                let gap = h.x - shape.x1 as f64;
                gap >= 0.0 && gap <= 4.0 * sp
            })
            .min_by(|a, b| a.x.total_cmp(&b.x));
        if let Some(head) = target {
            head.accidental = Some(alter);
        }
    }
}
