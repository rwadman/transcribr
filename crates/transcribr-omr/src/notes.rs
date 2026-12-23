//! Noteheads and stems (PLAN.md M4). Noteheads touch their stems and
//! beams, so they can't be found as separate shapes; instead every
//! staff position (line or space) is scanned for a solid ellipse
//! (filled head) or a ring around a hole (half and whole notes), with
//! sizes in staff spaces. Shapes that are too big to be one head (a
//! beam, a rest block, a cluster of text) fail the checks around it.

use image::GrayImage;

use crate::staff::Staff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadKind {
    /// Quarter notes and shorter.
    Filled,
    /// Half and whole notes (told apart by the stem).
    Hollow,
    /// A rhythm slash, as in "comp" and solo sections.
    Slash,
}

/// A detected notehead.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    /// Center, in image pixels.
    pub x: f64,
    pub y: f64,
    /// Staff position in half staff spaces: 0 is the bottom line, 8 the
    /// top line, negative below the staff.
    pub position: i32,
    pub kind: HeadKind,
    pub stem: Option<Stem>,
    /// Beams or flags on the stem: 1 for an eighth, 2 for a 16th, …
    pub beams: u8,
    /// Another number of beams there are signs of, where they disagree.
    pub maybe_beams: Option<u8>,
    /// An augmentation dot follows the head.
    pub dotted: bool,
    /// The accidental drawn before the head: -1 flat, 0 natural, 1 sharp.
    pub accidental: Option<i8>,
    /// A tie leaves the head, to the next note at its position.
    pub tied: bool,
    /// Printed small: a cue (the rhythm of another part).
    pub small: bool,
    /// An x notehead (cymbals and hi-hat in a drum part).
    pub cross: bool,
}

/// A notehead's stem: the column it's in and where it ends, away from
/// the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stem {
    pub x: u32,
    pub end_y: u32,
    pub up: bool,
}

/// Lowest and highest staff positions scanned: three ledger lines below
/// and above the staff.
const LOWEST: i32 = -6;
const HIGHEST: i32 = 14;

/// Finds noteheads on `staff` between columns `x0` and `x1` of `clean`
/// (staff lines removed; ink `0`).
pub fn detect_heads(clean: &GrayImage, staff: &Staff, x0: u32, x1: u32) -> Vec<Head> {
    let sp = staff.staff_space;
    let ink = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && (x as u32) < clean.width()
            && (y as u32) < clean.height()
            && clean.get_pixel(x as u32, y as u32)[0] == 0
    };

    let inner = ellipse_offsets(0.42 * sp, 0.3 * sp);
    let full = ellipse_offsets(0.55 * sp, 0.42 * sp);
    // A half note's hole is a thin slanted slit: test only its middle.
    let hole = ellipse_offsets(0.15 * sp, 0.06 * sp);
    let ring = ring_offsets(0.6 * sp, 0.45 * sp, 0.36 * sp, 0.25 * sp);
    let coverage = |offsets: &[(i64, i64)], x: i64, y: i64| {
        offsets
            .iter()
            .filter(|&&(dx, dy)| ink(x + dx, y + dy))
            .count() as f64
            / offsets.len().max(1) as f64
    };

    let mut heads = Vec::new();
    for position in LOWEST..=HIGHEST {
        let y = (staff.line_ys[4] - position as f64 * sp / 2.0).round() as i64;
        let mut filled_run: Option<(i64, i64)> = None;
        let mut hollow_run: Option<(i64, i64)> = None;
        let mut slash_run: Option<(i64, i64)> = None;
        let slashes_here = (2..=6).contains(&position);
        let mut runs: Vec<(HeadKind, i64, i64)> = Vec::new();
        for x in x0 as i64..=x1 as i64 + 1 {
            let in_range = x <= x1 as i64;
            let filled = in_range && ink(x, y) && coverage(&inner, x, y) >= 0.92;
            let hollow = in_range
                && !ink(x, y)
                && coverage(&hole, x, y) <= 0.2
                && coverage(&ring, x, y) >= 0.55
                && enclosed(&ink, x, y, 0.6 * sp);
            let slash = in_range && slashes_here && is_slash(&ink, x, y, sp);
            for (hit, run, kind) in [
                (filled, &mut filled_run, HeadKind::Filled),
                (hollow, &mut hollow_run, HeadKind::Hollow),
                (slash, &mut slash_run, HeadKind::Slash),
            ] {
                match (hit, *run) {
                    (true, None) => *run = Some((x, x)),
                    (true, Some((a, _))) => *run = Some((a, x)),
                    (false, Some((a, b))) => {
                        runs.push((kind, a, b));
                        *run = None;
                    }
                    (false, None) => {}
                }
            }
        }
        for (kind, a, b) in runs {
            // The test passes over a stretch of columns as wide as the
            // head minus the test ellipse; much wider is a beam or a
            // block, not a head.
            if (b - a) as f64 > 0.9 * sp {
                continue;
            }
            let xc = (a + b) as f64 / 2.0;
            let center = (xc.round() as i64, y);
            let fit = match kind {
                HeadKind::Filled => coverage(&full, center.0, center.1),
                HeadKind::Hollow => {
                    coverage(&ring, center.0, center.1) + 1.0 - coverage(&hole, center.0, center.1)
                }
                HeadKind::Slash => slash_centering(&ink, center.0, center.1, sp),
            };
            heads.push((
                Head {
                    x: xc,
                    y: y as f64,
                    position,
                    kind,
                    stem: None,
                    beams: 0,
                    maybe_beams: None,
                    dotted: false,
                    accidental: None,
                    tied: false,
                    small: false,
                    cross: false,
                },
                fit,
            ));
        }
    }

    // A head at one position also partly fits the positions next to it
    // (and two heads stacked a third apart fit where they touch); keep
    // whichever fills a whole head best.
    heads.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut kept: Vec<(Head, f64)> = Vec::new();
    for (head, fit) in heads {
        let clash = kept.iter().position(|(k, _)| {
            (k.x - head.x).abs() < 0.6 * sp && (k.position - head.position).abs() <= 1
        });
        match clash {
            Some(i) if fit > kept[i].1 => kept[i] = (head, fit),
            Some(_) => {}
            None => kept.push((head, fit)),
        }
    }
    let mut kept: Vec<Head> = kept.into_iter().map(|(h, _)| h).collect();

    for head in &mut kept {
        head.stem = find_stem(&ink, head, sp);
    }
    // Quarter notes and shorter always have a stem; without one, a solid
    // blob is a dot, a letter or part of a clef. A hollow head without a
    // stem is a whole note, which sits on or near the staff.
    // The end of a beam can look like a head, but the ink through its
    // middle runs on along the beam; even two touching heads (a second)
    // are under three spaces wide.
    kept.retain(|h| {
        let (x, y) = (h.x.round() as i64, h.y.round() as i64);
        let limit = (3.5 * sp) as i64;
        let run = |dir: i64| (0..limit).take_while(|&d| ink(x + dir * d, y)).count() as f64;
        h.kind != HeadKind::Filled || run(1) + run(-1) < 3.0 * sp
    });
    // A flag at the tip of a stem can look like a head with that stem;
    // a real head isn't at the far end of another head's stem.
    let tips: Vec<(u32, f64, f64)> = kept
        .iter()
        .filter_map(|h| h.stem.map(|s| (s.x, s.end_y as f64, h.y)))
        .collect();
    kept.retain(|h| {
        !tips.iter().any(|&(stem_x, end_y, owner_y)| {
            h.stem.is_some_and(|s| s.x.abs_diff(stem_x) <= 2)
                && (h.y - end_y).abs() <= 2.0 * sp
                && (h.y - owner_y).abs() >= 2.5 * sp
        })
    });
    // A note more than a step outside the staff stands on ledger lines;
    // without one, it's text (a lyric, a chord symbol) or a marking.
    kept.retain(|h| (-1..=9).contains(&h.position) || has_ledger_line(&ink, h, staff, sp));
    kept.retain(|h| match (h.kind, h.stem) {
        (HeadKind::Filled, stem) => stem.is_some(),
        (HeadKind::Hollow, Some(_)) => true,
        (HeadKind::Hollow, None) => (-4..=12).contains(&h.position),
        (HeadKind::Slash, _) => true,
    });
    for head in &mut kept {
        head.beams = head
            .stem
            .map_or(0, |stem| count_beams(&ink, head, stem, sp));
        head.dotted = has_dot(&ink, head.x, head.y, head.position, sp);
    }
    kept
}

/// Beams or flags on a stem: the separate strokes crossing a line just
/// beside the stem, near its tip (flags hang right of the stem; beams
/// run to either side).
pub(crate) fn count_beams(ink: &impl Fn(i64, i64) -> bool, head: &Head, stem: Stem, sp: f64) -> u8 {
    let tip = stem.end_y as i64;
    let toward_head: i64 = if stem.up { 1 } else { -1 };
    let length = (head.y - tip as f64).abs();
    let reach = (3.0 * sp).min(length - 0.9 * sp).max(0.0) as i64;
    let min_run = (0.2 * sp).max(2.0) as i64;
    let mut best = 0;
    for offset in [0.3, 0.5, -0.3, -0.5] {
        let x = stem.x as i64 + (offset * sp).round() as i64;
        let mut runs = 0;
        let mut run = 0;
        for d in 0..=reach {
            if ink(x, tip + toward_head * d) {
                run += 1;
            } else {
                if run >= min_run {
                    runs += 1;
                }
                run = 0;
            }
        }
        if run >= min_run {
            runs += 1;
        }
        best = best.max(runs);
    }
    best.min(4)
}

/// An augmentation dot after something at `(x, y)` on staff `position`:
/// a small round blob to its right, in the space (a head on a line has
/// its dot in the space above), with white around it.
pub(crate) fn has_dot(
    ink: &impl Fn(i64, i64) -> bool,
    x: f64,
    y: f64,
    position: i32,
    sp: f64,
) -> bool {
    let y = if position % 2 == 0 { y - sp / 2.0 } else { y };
    let core = ellipse_offsets(0.12 * sp, 0.12 * sp);
    let around = ring_offsets(0.45 * sp, 0.45 * sp, 0.3 * sp, 0.3 * sp);
    let yi = y.round() as i64;
    let from = (x + 0.8 * sp).round() as i64;
    let to = (x + 2.0 * sp).round() as i64;
    (from..=to).any(|xi| {
        core.iter().all(|&(dx, dy)| ink(xi + dx, yi + dy))
            && around
                .iter()
                .filter(|&&(dx, dy)| ink(xi + dx, yi + dy))
                .count()
                * 10
                <= around.len()
    })
}

/// A rhythm slash centered at `(x, y)`: a thick stroke rising to the
/// right at about 45°, about two spaces wide and tall, with white on either side of it and
/// past both of its ends (which pins it to one staff position).
fn is_slash(ink: &impl Fn(i64, i64) -> bool, x: i64, y: i64, sp: f64) -> bool {
    let (hx, hy) = (0.75 * sp, -0.8 * sp);
    let at = |t: f64, side: f64| {
        let len = (hx * hx + hy * hy).sqrt();
        let (px, py) = (-hy / len, hx / len);
        ink(
            x + (t * hx + side * px).round() as i64,
            y + (t * hy + side * py).round() as i64,
        )
    };
    let along = (-8..=8).filter(|&i| at(i as f64 / 10.0, 0.0)).count();
    let beside = (-6..=6)
        .filter(|&i| at(i as f64 / 10.0, 0.6 * sp) || at(i as f64 / 10.0, -0.6 * sp))
        .count();
    let past_ends = at(1.4, 0.0) || at(-1.4, 0.0);
    along >= 16 && beside <= 2 && !past_ends
}

/// How evenly a slash extends from `(x, y)` in both directions along it:
/// 1 at its middle, falling toward its ends.
fn slash_centering(ink: &impl Fn(i64, i64) -> bool, x: i64, y: i64, sp: f64) -> f64 {
    let reach = |dir: f64| {
        let mut t = 0.0;
        while t < 2.5 * sp {
            let (dx, dy) = (dir * t * 0.68, -dir * t * 0.73);
            if !ink(x + dx.round() as i64, y + dy.round() as i64) {
                break;
            }
            t += 1.0;
        }
        t
    };
    let (a, b) = (reach(1.0), reach(-1.0));
    1.0 - (a - b).abs() / (a + b).max(1.0)
}

/// The first ledger line between the staff and the head: a horizontal
/// stroke wider than the head, crossing below (or above) it at the
/// ledger position next to the staff.
fn has_ledger_line(ink: &impl Fn(i64, i64) -> bool, head: &Head, staff: &Staff, sp: f64) -> bool {
    let ledger = if head.position < 0 { -2.0 } else { 10.0 };
    let y = staff.line_ys[4] - ledger * sp / 2.0;
    let thickness = staff.line_thickness.max(1.0);
    let rows = (y - thickness).round() as i64..=(y + thickness).round() as i64;
    let half = (0.8 * sp) as i64;
    let x = head.x.round() as i64;
    rows.into_iter().any(|yy| {
        let run = |dir: i64| (0..=half).take_while(|&d| ink(x + dir * d, yy)).count() as f64;
        run(1) + run(-1) >= 1.3 * sp
    })
}

/// Ink is found in every direction from `(x, y)` within `reach`: the
/// white at the center is a hole, not open space.
fn enclosed(ink: &impl Fn(i64, i64) -> bool, x: i64, y: i64, reach: f64) -> bool {
    const DIRECTIONS: [(f64, f64); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (0.7, 0.7),
        (-0.7, 0.7),
        (0.7, -0.7),
        (-0.7, -0.7),
    ];
    DIRECTIONS.iter().all(|&(dx, dy)| {
        (1..=reach.ceil() as i64).any(|step| {
            let s = step as f64;
            ink(x + (dx * s).round() as i64, y + (dy * s).round() as i64)
        })
    })
}

/// A stem: a vertical stroke at the right edge of the head going up, or
/// at the left edge going down, at least 2.5 staff spaces long.
pub(crate) fn find_stem(ink: &impl Fn(i64, i64) -> bool, head: &Head, sp: f64) -> Option<Stem> {
    let y = head.y.round() as i64;
    let mut best: Option<(Stem, i64)> = None;
    for (up, from, to) in [
        (true, head.x + 0.3 * sp, head.x + 0.85 * sp),
        (false, head.x - 0.85 * sp, head.x - 0.3 * sp),
    ] {
        for x in from.round() as i64..=to.round() as i64 {
            let step = if up { -1 } else { 1 };
            let start = y + step * (0.2 * sp) as i64;
            let mut end = start;
            let mut gap = 0;
            let mut yy = start;
            loop {
                if ink(x, yy) {
                    end = yy;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 2 {
                        break;
                    }
                }
                yy += step;
                if (yy - y).abs() as f64 > 8.0 * sp {
                    break;
                }
            }
            let length = (end - y).abs();
            if length as f64 >= 2.5 * sp && best.is_none_or(|(_, l)| length > l) {
                best = Some((
                    Stem {
                        x: x as u32,
                        end_y: end.max(0) as u32,
                        up,
                    },
                    length,
                ));
            }
        }
    }
    best.map(|(stem, _)| stem)
}

fn ellipse_offsets(rx: f64, ry: f64) -> Vec<(i64, i64)> {
    let (ix, iy) = (rx.ceil() as i64, ry.ceil() as i64);
    let mut offsets = Vec::new();
    for dy in -iy..=iy {
        for dx in -ix..=ix {
            let (fx, fy) = (dx as f64 / rx.max(0.5), dy as f64 / ry.max(0.5));
            if fx * fx + fy * fy <= 1.0 {
                offsets.push((dx, dy));
            }
        }
    }
    offsets
}

/// Pixels inside the outer ellipse but outside the inner one.
fn ring_offsets(rx: f64, ry: f64, inner_rx: f64, inner_ry: f64) -> Vec<(i64, i64)> {
    let inner: std::collections::HashSet<(i64, i64)> =
        ellipse_offsets(inner_rx, inner_ry).into_iter().collect();
    ellipse_offsets(rx, ry)
        .into_iter()
        .filter(|o| !inner.contains(o))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    fn staff() -> Staff {
        Staff {
            line_ys: [20.0, 32.0, 44.0, 56.0, 68.0],
            staff_space: 12.0,
            line_thickness: 1.0,
        }
    }

    fn blank() -> GrayImage {
        GrayImage::from_pixel(200, 120, Luma([255]))
    }

    fn fill_ellipse(
        image: &mut GrayImage,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        hole: Option<(f64, f64)>,
    ) {
        for y in 0..image.height() {
            for x in 0..image.width() {
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                let outside_hole =
                    hole.is_none_or(|(hx, hy)| (dx / hx).powi(2) + (dy / hy).powi(2) > 1.0);
                if (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.0 && outside_hole {
                    image.put_pixel(x, y, Luma([0]));
                }
            }
        }
    }

    #[test]
    fn filled_head_with_stem_up_on_the_middle_line() {
        let mut image = blank();
        fill_ellipse(&mut image, 60.0, 44.0, 7.5, 5.5, None);
        for y in 10..44 {
            image.put_pixel(67, y, Luma([0]));
        }
        let heads = detect_heads(&image, &staff(), 0, 199);
        assert_eq!(heads.len(), 1);
        assert_eq!(heads[0].position, 4);
        assert_eq!(heads[0].kind, HeadKind::Filled);
        let stem = heads[0].stem.unwrap();
        assert!(stem.up && stem.end_y <= 12);
    }

    #[test]
    fn hollow_head_in_a_space() {
        let mut image = blank();
        fill_ellipse(&mut image, 100.0, 50.0, 7.5, 5.5, Some((4.5, 2.5)));
        let heads = detect_heads(&image, &staff(), 0, 199);
        assert_eq!(heads.len(), 1);
        assert_eq!(heads[0].position, 3);
        assert_eq!(heads[0].kind, HeadKind::Hollow);
        assert!(heads[0].stem.is_none());
    }

    #[test]
    fn a_beam_is_not_a_head() {
        let mut image = blank();
        for y in 40..46 {
            for x in 30..150 {
                image.put_pixel(x, y, Luma([0]));
            }
        }
        assert!(detect_heads(&image, &staff(), 0, 199).is_empty());
    }
}
