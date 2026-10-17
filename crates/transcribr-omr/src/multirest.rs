//! Multi-bar rests: the H-shaped bar across the middle of the staff, and
//! the count engraved above it. The count is critical — if it's wrong,
//! every later measure is shifted — so a count that can't be read
//! confidently is flagged rather than trusted.

use image::{GenericImageView, GrayImage, Luma};
use imageproc::region_labelling::{connected_components, Connectivity};

use crate::digits::{DigitTemplates, Glyph};
use crate::staff::Staff;

#[derive(Debug, Clone, PartialEq)]
pub struct MultiRest {
    /// The count read above the bar; `None` if no digits were found.
    pub count: Option<u32>,
    /// Every digit matched its template clearly.
    pub confident: bool,
    /// The normalized digit glyphs, left to right (used to build the
    /// templates themselves).
    pub digits: Vec<Glyph>,
}

/// The thick horizontal bar of a multi-bar rest in columns `x0..=x1`,
/// as an inclusive column range. `clean` must have staff lines removed:
/// the bar is found as a long run on the middle line's row, which is
/// only ink there where something crosses the line.
pub(crate) fn find_bar(clean: &GrayImage, staff: &Staff, x0: u32, x1: u32) -> Option<(u32, u32)> {
    let sp = staff.staff_space;
    let y = staff.line_ys[2].round() as u32;
    let from = x0 + (sp / 2.0) as u32;
    let to = x1
        .saturating_sub((sp / 2.0) as u32)
        .min(clean.width().saturating_sub(1));
    if y >= clean.height() || from >= to {
        return None;
    }

    let mut best: Option<(u32, u32)> = None;
    let mut run: Option<(u32, u32)> = None;
    for x in from..=to {
        if clean.get_pixel(x, y)[0] != 0 {
            continue;
        }
        run = match run {
            Some((start, last)) if x - last <= 3 => Some((start, x)),
            _ => Some((x, x)),
        };
        let current = run.unwrap();
        if best.is_none_or(|(a, b)| current.1 - current.0 > b - a) {
            best = Some(current);
        }
    }
    let (a, b) = best?;
    if ((b - a + 1) as f64) < 2.0 * sp {
        return None;
    }

    let thick_enough = [0.25, 0.5, 0.75].iter().all(|frac| {
        let x = a + ((b - a) as f64 * frac) as u32;
        let thickness = vertical_extent(clean, x, y);
        thickness as f64 >= 0.3 * sp && thickness as f64 <= 1.5 * sp
    });
    let shaped = thick_enough
        && has_serif(clean, staff, a, y)
        && has_serif(clean, staff, b, y)
        && staff_otherwise_empty(clean, staff, a, b);
    shaped.then_some((a, b))
}

/// The short vertical stroke at each end of the bar, from the second to
/// the fourth line. (A beam lying on the middle line has stems at its
/// ends instead, running much further in one direction.)
fn has_serif(clean: &GrayImage, staff: &Staff, end_x: u32, y: u32) -> bool {
    let sp = staff.staff_space;
    let reach = (sp / 2.0) as u32;
    (end_x.saturating_sub(reach)..=(end_x + reach).min(clean.width() - 1)).any(|x| {
        let extent = vertical_extent(clean, x, y) as f64;
        (1.5 * sp..=2.6 * sp).contains(&extent)
    })
}

/// Apart from the bar and its serifs (within a space and a bit of the
/// middle line), a multi-bar rest leaves the staff empty; notes always
/// put a notehead or stem there.
fn staff_otherwise_empty(clean: &GrayImage, staff: &Staff, a: u32, b: u32) -> bool {
    let sp = staff.staff_space;
    let middle = staff.line_ys[2];
    let bands = [
        (staff.top(), middle - 1.2 * sp),
        (middle + 1.2 * sp, staff.bottom()),
    ];
    let mut ink = 0usize;
    let mut total = 0usize;
    for (y0, y1) in bands {
        for y in (y0.round() as u32)..=(y1.round() as u32).min(clean.height() - 1) {
            for x in a..=b {
                total += 1;
                ink += (clean.get_pixel(x, y)[0] == 0) as usize;
            }
        }
    }
    total > 0 && (ink as f64) < 0.03 * total as f64
}

/// Contiguous ink rows through `(x, y)`.
fn vertical_extent(image: &GrayImage, x: u32, y: u32) -> u32 {
    let ink = |yy: u32| image.get_pixel(x, yy)[0] == 0;
    if !ink(y) {
        return 0;
    }
    let mut top = y;
    while top > 0 && ink(top - 1) {
        top -= 1;
    }
    let mut bottom = y;
    while bottom + 1 < image.height() && ink(bottom + 1) {
        bottom += 1;
    }
    bottom - top + 1
}

/// The digit glyphs engraved above a multi-bar rest's bar, left to right:
/// connected shapes one to three and a half spaces tall, centered over
/// the bar, and sharing one baseline band.
pub(crate) fn count_glyphs(binary: &GrayImage, staff: &Staff, bar: (u32, u32)) -> Vec<Glyph> {
    let sp = staff.staff_space;
    let y0 = (staff.top() - 4.0 * sp).max(0.0) as u32;
    let y1 = (staff.top() - 0.3 * sp).max(0.0) as u32;
    let x0 = bar.0.saturating_sub(sp as u32);
    let x1 = (bar.1 + sp as u32).min(binary.width().saturating_sub(1));
    if y1 <= y0 || x1 <= x0 {
        return Vec::new();
    }
    let crop = binary.view(x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    let labels = connected_components(&crop, Connectivity::Eight, Luma([255u8]));

    #[derive(Clone, Copy)]
    struct Bounds {
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
    }
    let mut bounds: Vec<Option<Bounds>> = Vec::new();
    for (x, y, label) in labels.enumerate_pixels() {
        let label = label[0] as usize;
        if label == 0 {
            continue;
        }
        if bounds.len() <= label {
            bounds.resize(label + 1, None);
        }
        let b = bounds[label].get_or_insert(Bounds {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
        });
        b.x0 = b.x0.min(x);
        b.y0 = b.y0.min(y);
        b.x1 = b.x1.max(x);
        b.y1 = b.y1.max(y);
    }

    let mut shapes: Vec<(usize, Bounds)> = bounds
        .iter()
        .enumerate()
        .filter_map(|(label, b)| b.map(|b| (label, b)))
        .filter(|(_, b)| (1.0 * sp..=3.5 * sp).contains(&((b.y1 - b.y0 + 1) as f64)))
        .collect();
    shapes.sort_by_key(|(_, b)| b.x0);

    // The count is centered over the bar: start from the shape nearest
    // the bar's center and take neighbours that sit on the same line, are
    // about as tall, and leave only a digit-sized gap. Text such as a
    // tempo or style marking above the same bar is left out.
    let bar_center = (bar.0 + bar.1) as f64 / 2.0 - x0 as f64;
    let center = |b: &Bounds| (b.x0 + b.x1) as f64 / 2.0;
    let Some(anchor) = (0..shapes.len())
        .min_by(|&i, &j| {
            let di = (center(&shapes[i].1) - bar_center).abs();
            let dj = (center(&shapes[j].1) - bar_center).abs();
            di.total_cmp(&dj)
        })
        .filter(|&i| (center(&shapes[i].1) - bar_center).abs() <= 1.5 * sp)
    else {
        return Vec::new();
    };
    let anchor_bounds = shapes[anchor].1;
    // `left` and `right` are adjacent shapes; `c` is the one being added.
    let same_number = |left: &Bounds, right: &Bounds, c: &Bounds| {
        let gap = right.x0 as f64 - left.x1 as f64;
        let overlap = c.y1.min(anchor_bounds.y1) as i64 - c.y0.max(anchor_bounds.y0) as i64 + 1;
        let height = (c.y1 - c.y0 + 1) as f64;
        let anchor_height = (anchor_bounds.y1 - anchor_bounds.y0 + 1) as f64;
        gap <= 0.6 * sp
            && overlap as f64 >= 0.8 * height.min(anchor_height)
            && (height / anchor_height - 1.0).abs() <= 0.25
    };
    let mut first = anchor;
    while first > 0 && same_number(&shapes[first - 1].1, &shapes[first].1, &shapes[first - 1].1) {
        first -= 1;
    }
    let mut last = anchor;
    while last + 1 < shapes.len()
        && same_number(&shapes[last].1, &shapes[last + 1].1, &shapes[last + 1].1)
    {
        last += 1;
    }
    let shapes = shapes[first..=last].to_vec();

    shapes
        .into_iter()
        .map(|(label, b)| {
            let glyph = GrayImage::from_fn(b.x1 - b.x0 + 1, b.y1 - b.y0 + 1, |x, y| {
                let own = labels.get_pixel(b.x0 + x, b.y0 + y)[0] as usize == label;
                Luma([if own { 0 } else { 255 }])
            });
            Glyph::from_crop(&glyph)
        })
        .collect()
}

/// Reads the count from its digit glyphs. A count below 2 isn't a
/// multi-bar rest (MuseScore numbers single rest measures "1" when
/// multi-bar rests are on), so it is reported as unreadable.
pub(crate) fn read_count(templates: &DigitTemplates, digits: Vec<Glyph>) -> MultiRest {
    let readings: Vec<_> = digits.iter().map(|g| templates.classify(g)).collect();
    let count =
        if !readings.is_empty() && readings.len() <= 3 && readings.iter().all(Option::is_some) {
            readings
                .iter()
                .flatten()
                .try_fold(0u32, |acc, r| {
                    acc.checked_mul(10)?.checked_add(r.digit as u32)
                })
                .filter(|&n| n >= 2)
        } else {
            None
        };
    let confident = count.is_some() && readings.iter().flatten().all(|r| r.is_confident());
    MultiRest {
        count,
        confident,
        digits,
    }
}
