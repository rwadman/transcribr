//! Noteheads, rests and what hangs on them, from the learned detector
//! (PLAN.md M6, `transcribr-detector`) instead of the pixel tests in
//! `notes` and `rests`. The detector names each symbol's kind and box
//! and keeps working on scans and photos where those tests fail; the
//! staff gives each head its position, and stems, beams and ties are
//! still measured on the ink, where they connect.

use image::GrayImage;
use transcribr_ir::Mark;

use crate::events::{PrintedMark, TupletNumber};
use crate::layout::Barline;
use crate::notes::{self, Head, HeadKind, Stem};
use crate::rests::{Rest, RestKind};
use crate::staff::Staff;
use crate::ties::attach_ties;

/// A symbol the learned detector found, in pixels of the page it was
/// given (the same page the layout is read from).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Found {
    /// The detector's class name: `noteheadBlack`, `rest8th`,
    /// `accidentalFlat`, …
    pub class: String,
    pub score: f32,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// For a box of text, what the text reader read in it.
    pub text: Option<String>,
}

impl Found {
    pub fn x(&self) -> f64 {
        (self.x0 + self.x1) / 2.0
    }

    pub fn y(&self) -> f64 {
        (self.y0 + self.y1) / 2.0
    }

    fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

/// How far from a staff its symbols can be, in staff spaces: ledger
/// lines, flags and dots reach that far; chord symbols and lyrics further
/// out are not wanted.
const REACH: f64 = 6.0;

/// Which of `staves`, all those of the page, each symbol belongs to: the
/// nearest, if it is within [`REACH`] of it, but for a notehead between
/// two staves the one its ledger lines lead to. What is only looked up at
/// a head or its stem ([`goes_with_a_head`]) is given to every staff in
/// reach, for it may be nearer to another than its head is.
pub fn by_staff<'a>(found: &'a [Found], staves: &[&Staff]) -> Vec<Vec<&'a Found>> {
    let ledgers: Vec<&Found> = found.iter().filter(|f| f.class == "ledger").collect();
    let mut out = vec![Vec::new(); staves.len()];
    for f in found {
        let y = f.y();
        let mut near: Vec<(usize, f64)> = staves
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let beyond = (s.top() - y).max(y - s.bottom()).max(0.0);
                (i, beyond / s.staff_space)
            })
            .filter(|&(_, d)| d <= REACH)
            .collect();
        if goes_with_a_head(&f.class) {
            for (i, _) in near {
                out[i].push(f);
            }
            continue;
        }
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        let owner = match near[..] {
            [] => continue,
            [(i, _)] => i,
            [(i, d), (j, _), ..] => {
                let led = |k: usize| led_to(f, staves[k], &ledgers);
                let further = f.class.starts_with("notehead") && d > 1.0;
                if further && led(j) > led(i) + 0.5 {
                    j
                } else {
                    i
                }
            }
        };
        out[owner].push(f);
    }
    out
}

/// Whether symbols of this class count only where they are attached to a
/// notehead or its stem.
fn goes_with_a_head(class: &str) -> bool {
    matches!(class, "stem" | "beam" | "augmentationDot")
        || class.starts_with("flag")
        || class.starts_with("accidental")
}

/// How many of the ledger lines that `head` would need to be on `staff`
/// are there, as a share of them.
fn led_to(head: &Found, staff: &Staff, ledgers: &[&Found]) -> f64 {
    let sp = staff.staff_space;
    let (edge, away) = if head.y() < staff.top() {
        (staff.top(), -1.0)
    } else {
        (staff.bottom(), 1.0)
    };
    let needed = (((head.y() - edge).abs() + 0.25 * sp) / sp).floor() as usize;
    if needed == 0 {
        return 1.0;
    }
    let there = (1..=needed)
        .filter(|&k| {
            let y = edge + away * k as f64 * sp;
            ledgers
                .iter()
                .any(|l| (l.y() - y).abs() < 0.3 * sp && l.x0 < head.x() && head.x() < l.x1)
        })
        .count();
    there as f64 / needed as f64
}

/// The staff position (half spaces above the bottom line) at height `y`.
fn position(staff: &Staff, y: f64) -> i32 {
    ((staff.line_ys[4] - y) / (staff.staff_space / 2.0)).round() as i32
}

/// The noteheads among `found` (one staff's symbols) between columns `x0`
/// and `x1`, with their accidentals, dots and flags; stems, beams and
/// ties are read from `clean` (staff lines removed, ink `0`).
pub fn heads(clean: &GrayImage, staff: &Staff, found: &[&Found], x0: u32, x1: u32) -> Vec<Head> {
    let sp = staff.staff_space;
    let inside = |f: &&&Found| f.x() >= x0 as f64 && f.x() <= x1 as f64;
    let ink = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && (x as u32) < clean.width()
            && (y as u32) < clean.height()
            && clean.get_pixel(x as u32, y as u32)[0] == 0
    };
    // A cue's heads are about three quarters the height of the staff's
    // usual ones; the boxes vary by a tenth or so, so compare with those.
    let mut heights: Vec<f64> = found
        .iter()
        .filter(|f| f.class.starts_with("notehead") && !f.class.starts_with("noteheadSlash"))
        .map(|f| f.height())
        // A head on a ledger line shares its centre with the line, and the
        // model's one box per centre can come out as the line's.
        .filter(|&h| h >= 0.5 * sp)
        .collect();
    heights.sort_by(f64::total_cmp);
    let usual = heights.get(heights.len() / 2).copied().unwrap_or(1.08 * sp);
    let mut heads: Vec<Head> = found
        .iter()
        .filter(inside)
        .filter(|f| surest(f, found, "notehead", sp))
        .filter_map(|f| {
            let (kind, cross) = match f.class.as_str() {
                "noteheadBlack" => (HeadKind::Filled, false),
                "noteheadXBlack" => (HeadKind::Filled, true),
                "noteheadHalf" | "noteheadWhole" => (HeadKind::Hollow, false),
                "noteheadXHollow" => (HeadKind::Hollow, true),
                "noteheadSlash" | "noteheadSlashHollow" => (HeadKind::Slash, false),
                _ => return None,
            };
            let y = f.y();
            Some(Head {
                x: f.x(),
                y,
                position: position(staff, y),
                kind,
                stem: None,
                beams: 0,
                maybe_beams: None,
                dotted: false,
                accidental: None,
                tied: false,
                small: kind != HeadKind::Slash
                    && f.height() >= 0.5 * sp
                    && f.height() < 0.85 * usual,
                cross,
            })
        })
        .collect();
    heads.sort_by(|a, b| a.x.total_cmp(&b.x));

    // Flags hang from the stem's tip; each says how many beams the note
    // has, as a beam would.
    let flags: Vec<(&Found, u8)> = found
        .iter()
        .filter(inside)
        .filter_map(|f| {
            let n = match f.class.as_str() {
                "flag8thUp" | "flag8thDown" => 1,
                "flag16thUp" | "flag16thDown" => 2,
                "flag32ndUp" | "flag32ndDown" => 3,
                _ => return None,
            };
            Some((*f, n))
        })
        .collect();
    let beams: Vec<&Found> = found
        .iter()
        .filter(|f| f.class == "beam")
        .copied()
        .collect();
    let stems: Vec<&Found> = found
        .iter()
        .filter(|f| f.class == "stem")
        .copied()
        .collect();
    for head in &mut heads {
        head.stem = notes::find_stem(&ink, head, sp).or_else(|| learned_stem(&stems, head, sp));
        if let Some(stem) = head.stem {
            let flag = flags
                .iter()
                .filter(|(f, _)| {
                    (f.x0 - stem.x as f64).abs() <= 0.6 * sp
                        && (stem.end_y as f64) >= f.y0 - sp
                        && (stem.end_y as f64) <= f.y1 + sp
                })
                .map(|&(_, n)| n)
                .max()
                .unwrap_or(0);
            // The detector is seldom wrong about beams and flags, while the
            // ink beside a stem is also that of slurs, accidentals and bits
            // of staff lines: where the two disagree, that is a doubt.
            let seen = beams_at(&beams, stem, sp).max(flag);
            let ink = notes::count_beams(&ink, head, stem, sp);
            head.beams = seen;
            head.maybe_beams = (ink != seen).then_some(ink);
        }
    }

    // Each dot goes to the nearest head on its left, in the same space
    // or the space above a head on a line.
    for dot in found
        .iter()
        .filter(inside)
        .filter(|f| f.class == "augmentationDot")
    {
        let target = heads
            .iter_mut()
            .filter(|h| {
                let gap = dot.x() - h.x;
                gap > 0.3 * sp && gap < 2.5 * sp && (dot.y() - h.y).abs() < 0.8 * sp
            })
            .min_by(|a, b| a.x.total_cmp(&b.x).reverse());
        if let Some(head) = target {
            head.dotted = true;
        }
    }

    // Each accidental goes to the nearest head to its right at the staff
    // position it marks: a sharp's or natural's middle, a flat's bowl.
    let mut accidentals: Vec<&Found> = found
        .iter()
        .filter(inside)
        .filter(|f| f.class.starts_with("accidental"))
        .copied()
        .collect();
    // In a chord, accidentals stack leftwards; the nearest go first.
    accidentals.sort_by(|a, b| b.x().total_cmp(&a.x()));
    for acc in accidentals {
        let (alter, anchor) = match acc.class.as_str() {
            "accidentalSharp" => (1, acc.y()),
            "accidentalNatural" => (0, acc.y()),
            "accidentalFlat" => (-1, acc.y1 - 0.5 * sp),
            "accidentalDoubleSharp" => (2, acc.y()),
            "accidentalDoubleFlat" => (-2, acc.y1 - 0.5 * sp),
            _ => continue,
        };
        let at = position(staff, anchor);
        let target = heads
            .iter_mut()
            .filter(|h| (h.position - at).abs() <= 1 && h.accidental.is_none())
            .filter(|h| {
                let gap = h.x - acc.x1;
                gap >= -0.2 * sp && gap <= 4.0 * sp
            })
            .min_by_key(|h| ((h.position - at).abs(), (h.x * 8.0) as i64));
        if let Some(head) = target {
            head.accidental = Some(alter);
        }
    }

    attach_ties(clean, staff, &mut heads, x0, x1);
    heads
}

/// The stem the detector found beside `head`, if the ink didn't show one:
/// a stem box at the head's right edge rising from it, or at its left
/// edge falling.
fn learned_stem(stems: &[&Found], head: &Head, sp: f64) -> Option<Stem> {
    stems
        .iter()
        .filter(|s| s.y1 - s.y0 >= 2.0 * sp)
        .find_map(|s| {
            let x = s.x();
            let up =
                (x - (head.x + 0.55 * sp)).abs() <= 0.35 * sp && (s.y1 - head.y).abs() <= 0.8 * sp;
            let down =
                (x - (head.x - 0.55 * sp)).abs() <= 0.35 * sp && (s.y0 - head.y).abs() <= 0.8 * sp;
            (up || down).then(|| Stem {
                x: x.round().max(0.0) as u32,
                end_y: (if up { s.y0 } else { s.y1 }).max(0.0) as u32,
                up,
            })
        })
}

/// How many of the detector's beams cross `stem` near its tip. A beam's
/// box is that of a slanted bar, so the beam runs along one of its
/// diagonals; either one passing the tip's stretch of the stem counts.
fn beams_at(beams: &[&Found], stem: Stem, sp: f64) -> u8 {
    let x = stem.x as f64;
    let tip = stem.end_y as f64;
    // From just beyond the tip to three spaces back toward the head.
    let (lo, hi) = if stem.up {
        (tip - 0.6 * sp, tip + 3.0 * sp)
    } else {
        (tip - 3.0 * sp, tip + 0.6 * sp)
    };
    let n = beams
        .iter()
        .filter(|b| b.x0 - 0.2 * sp <= x && x <= b.x1 + 0.2 * sp)
        .filter(|b| {
            let t = ((x - b.x0) / (b.x1 - b.x0).max(1.0)).clamp(0.0, 1.0);
            let half = 0.25 * sp;
            let falling = b.y0 + half + t * (b.y1 - b.y0 - 2.0 * half);
            let rising = b.y1 - half - t * (b.y1 - b.y0 - 2.0 * half);
            [falling, rising].iter().any(|&y| lo <= y && y <= hi)
        })
        .count();
    n.min(4) as u8
}

/// Where `staff` ends, if its lines were lost sight of at `right`, before
/// the column `usual` where the page's staves end (they rise or fall on a
/// page that isn't flat): at the last barline the detector found there,
/// with music leading to it.
pub fn end_of_staff(staff: &Staff, found: &[Found], right: u32, usual: u32) -> u32 {
    let sp = staff.staff_space;
    let middle = (staff.top() + staff.bottom()) / 2.0;
    let (from, to) = (right as f64, usual as f64 + 1.5 * sp);
    let music = |x: f64| {
        found.iter().any(|f| {
            (f.class.starts_with("notehead") || f.class.starts_with("rest"))
                && (f.y() - middle).abs() < 5.0 * sp
                && from - 4.0 * sp < f.x()
                && f.x() < x
        })
    };
    found
        .iter()
        .filter(|f| f.class == "barline" && f.x() > from && f.x() <= to)
        .filter(|f| (f.y() - middle).abs() < sp && f.height() < 6.0 * sp)
        .filter(|f| music(f.x()))
        .map(|f| f.x1.round() as u32)
        .fold(right, u32::max)
}

/// The column (centre) of each repeat dot found in `staff`.
pub fn repeat_dots(staff: &Staff, found: &[Found]) -> Vec<f64> {
    found
        .iter()
        .filter(|f| f.class == "repeatDot")
        .filter(|f| f.y() > staff.top() && f.y() < staff.bottom())
        .map(Found::x)
        .collect()
}

/// `barlines` (found in the pixels, left to right) together with those
/// the detector found across `staff` that they lack: on a scan, broken
/// strokes and noise hide many from the pixel test. A barline at the
/// staff's start, `left`, opens the system and isn't a measure's; one
/// past its end, `right`, isn't on the staff at all (the edge of a
/// scanned page, say), as for the pixel test.
pub fn with_barlines(
    mut barlines: Vec<Barline>,
    staff: &Staff,
    found: &[Found],
    left: u32,
    right: u32,
) -> Vec<Barline> {
    let sp = staff.staff_space;
    for f in found.iter().filter(|f| f.class == "barline") {
        // A barline joining a system's staves is one box over them all.
        // On a staff that isn't level, a single one can be a little off.
        let level = f.y0 <= staff.top() + 0.6 * sp && f.y1 >= staff.bottom() - 0.6 * sp;
        let whole = f.height() > 3.5 * sp && f.height() < 6.0 * sp;
        let near = (f.y() - (staff.top() + staff.bottom()) / 2.0).abs() < sp;
        if !level && !(whole && near) {
            continue;
        }
        if f.x1 <= left as f64 + sp || f.x0 > right as f64 + sp {
            continue;
        }
        let near = barlines
            .iter()
            .any(|b| b.x0 as f64 - sp <= f.x1 && f.x0 <= b.x1 as f64 + sp);
        if near {
            continue;
        }
        barlines.push(Barline {
            x0: f.x0.max(0.0) as u32,
            x1: f.x1.max(0.0) as u32,
            ..Barline::default()
        });
    }
    barlines.sort_by_key(|b| b.x0);
    // A double or final barline is two strokes the detector may box
    // apart.
    let mut grouped: Vec<Barline> = Vec::new();
    for b in barlines {
        match grouped.last_mut() {
            Some(g) if (b.x0 as f64 - g.x1 as f64) <= sp => {
                g.x1 = g.x1.max(b.x1);
            }
            _ => grouped.push(b),
        }
    }
    grouped
}

/// The class of a tuplet's number read as text, in the gap
/// of its bracket: one of [`bracket_gaps`]. The detector itself only knows
/// single digits.
pub const TUPLET_TEXT: &str = "tupletText";

/// The gaps in the middle of the tuplet brackets among `found`, where their
/// numbers are: for each, where it begins and ends and how high it can be
/// (the ends of a bracket point up or down, and the box of each side has
/// its line at the other edge). `sp` is the staff space.
pub fn bracket_gaps(found: &[Found], sp: f64) -> Vec<(f64, f64, [f64; 2])> {
    let sides: Vec<&Found> = found
        .iter()
        .filter(|f| f.class == "tuplet" && f.score >= TUPLET_SURE && f.x1 - f.x0 > 0.5 * sp)
        .collect();
    let mut gaps = Vec::new();
    for left in &sides {
        let right = sides
            .iter()
            .filter(|r| {
                let gap = r.x0 - left.x1;
                gap > 0.6 * sp && gap < 5.0 * sp && (r.y() - left.y()).abs() < 1.5 * sp
            })
            // The two sides are as long.
            .filter(|r| ((r.x1 - r.x0) - (left.x1 - left.x0)).abs() < 1.5 * sp)
            .min_by(|a, b| a.x0.total_cmp(&b.x0));
        if let Some(right) = right {
            let edges = [(left.y0 + right.y0) / 2.0, (left.y1 + right.y1) / 2.0];
            gaps.push((left.x1, right.x0, edges));
        }
    }
    gaps
}

/// How sure the detector must be of a tuplet number: they are rare, and
/// one that isn't there spoils its whole measure.
const TUPLET_SURE: f32 = 0.5;

/// The tuplet numbers the detector read between columns `x0` and `x1`,
/// left to right, with their brackets.
pub fn tuplet_numbers(staff: &Staff, found: &[&Found], x0: u32, x1: u32) -> Vec<TupletNumber> {
    let sp = staff.staff_space;
    let here = || {
        found
            .iter()
            .filter(|f| f.score >= TUPLET_SURE && f.x() >= x0 as f64 && f.x() <= x1 as f64)
    };
    let read = here().filter_map(|f| {
        let text = f.text.as_deref().filter(|_| f.class == TUPLET_TEXT)?;
        let (n, normal) = crate::text::tuplet_ratio(text)?;
        Some((*f, n, normal))
    });
    let digits =
        here().filter_map(|f| Some((*f, f.class.strip_prefix("tuplet")?.parse().ok()?, None)));
    let mut sure: Vec<(&Found, u8, Option<u8>)> = read.chain(digits).collect();
    // Two numbers read together say more than either digit of them; a
    // single digit the detector knows better.
    let rank = |n: u8, normal: Option<u8>| match (normal, n) {
        (Some(_), _) | (None, 10..) => 0,
        _ => 1,
    };
    sure.sort_by(|a, b| {
        let digit = |f: &Found| f.class != TUPLET_TEXT;
        (rank(a.1, a.2).cmp(&rank(b.1, b.2)))
            .then(digit(b.0).cmp(&digit(a.0)))
            .then(b.0.score.total_cmp(&a.0.score))
    });
    // One number in one place: the surest.
    let mut marks: Vec<TupletNumber> = Vec::new();
    for (f, n, normal) in sure {
        // (The digits of a ratio are inside it, further from its middle.)
        let taken = |m: &TupletNumber| {
            let reach = if m.normal.is_some() || m.n >= 10 {
                2.0
            } else {
                1.0
            };
            (m.x - f.x()).abs() < reach * sp && (m.y - f.y()).abs() < sp
        };
        if marks.iter().any(taken) {
            continue;
        }
        // The two sides of its bracket are boxes of their own, that begin
        // next to it.
        let sides = found.iter().filter(|s| {
            s.class == "tuplet" && s.x1 - s.x0 > sp && s.y0 - sp < f.y() && f.y() < s.y1 + sp
        });
        let (mut left, mut right) = (None, None);
        for side in sides {
            if (side.x1 - f.x0).abs() < sp {
                left = Some(side.x0);
            } else if (side.x0 - f.x1).abs() < sp {
                right = Some(side.x1);
            }
        }
        marks.push(TupletNumber {
            normal,
            left,
            right,
            ..TupletNumber::lone(f.x(), f.y(), n)
        });
    }
    marks.sort_by(|a, b| a.x.total_cmp(&b.x));
    marks
}

/// The marks among `found` (one staff's symbols) at the notes and rests
/// between columns `x0` and `x1`, whose noteheads are `heads`.
pub fn note_marks(
    staff: &Staff,
    found: &[&Found],
    heads: &[Head],
    x0: u32,
    x1: u32,
) -> Vec<PrintedMark> {
    let sp = staff.staff_space;
    let mut marks: Vec<PrintedMark> = found
        .iter()
        .filter(|f| f.x() >= x0 as f64 && f.x() <= x1 as f64)
        .filter_map(|f| {
            let mark = match f.class.as_str() {
                "staccato" => Mark::Staccato,
                "tenuto" => Mark::Tenuto,
                "accent" => Mark::Accent,
                "marcato" => Mark::Marcato,
                "fermata" => Mark::Fermata,
                "trill" if has_line(f, found, sp) => Mark::TrillLine,
                "trill" => Mark::Trill,
                "shortTrill" => Mark::ShortTrill,
                "mordent" => Mark::Mordent,
                "turn" => Mark::Turn,
                "invertedTurn" => Mark::InvertedTurn,
                "stopped" => Mark::Stopped,
                "open" => Mark::Open,
                "breath" => Mark::Breath,
                "caesura" => Mark::Caesura,
                _ => return None,
            };
            Some(PrintedMark {
                mark,
                x: f.x(),
                y: f.y(),
            })
        })
        .collect();
    marks.extend(slides(found, heads, sp));
    marks
}

/// Whether a wavy line runs on from `trill`.
fn has_line(trill: &Found, found: &[&Found], sp: f64) -> bool {
    found.iter().filter(|f| f.class == "trillLine").any(|line| {
        // The ends of a long line are found less exactly.
        let loose = sp + 0.1 * (line.x1 - line.x0);
        (line.x0 - trill.x1).abs() < loose
            && line.y1 > trill.y0 - 0.5 * sp
            && line.y0 < trill.y1 + 0.5 * sp
    })
}

/// The side of a note a slide is drawn at, or on to the next note.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Before,
    After,
    On,
}

/// The falls, doits, scoops, plops and glissandos among `found`, each at
/// the one of `heads` it is drawn from or to. Those of notes in another
/// measure are left for it.
fn slides(found: &[&Found], heads: &[Head], sp: f64) -> Vec<PrintedMark> {
    let half = 0.6 * sp;
    // Where a head starts, its accidental included.
    let start = |h: &Head| {
        found
            .iter()
            .filter(|f| f.class.starts_with("accidental") && f.y0 < h.y && h.y < f.y1)
            .filter(|f| (-0.3 * sp..1.0 * sp).contains(&(h.x - half - f.x1)))
            .map(|f| f.x0)
            .fold(h.x - half, f64::min)
    };
    // The head closest to an end of the line: `gap` is how far the line
    // is beside it, `end` the height of that end.
    let nearest = |f: &Found, end: Option<f64>, gap: &dyn Fn(&Head) -> f64| {
        heads
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let beside = gap(h);
                // A glyph's end at the note can be anywhere along it.
                let beyond = (f.y0 - h.y).max(h.y - f.y1).max(0.0);
                let off = end.map_or(beyond, |end| (h.y - end).abs());
                ((-0.6 * sp..2.0 * sp).contains(&beside) && beyond < 1.3 * sp)
                    .then_some((i, beside.abs() + 0.5 * off))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let mut lines: Vec<&&Found> = found
        .iter()
        .filter(|f| f.class.starts_with("slide") || f.class.starts_with("glissando"))
        .collect();
    lines.sort_by(|a, b| b.score.total_cmp(&a.score));
    // One at each side of a head: the surest, should the detector see two
    // kinds of line in one.
    let mut taken: Vec<(usize, Side)> = Vec::new();
    let mut out = Vec::new();
    for f in lines {
        let after = |end| nearest(f, end, &|h: &Head| f.x0 - (h.x + half));
        let before = |end| nearest(f, end, &|h: &Head| start(h) - f.x1);
        let (up, wavy) = match f.class.as_str() {
            "glissando" | "glissandoWavy" => {
                let mark = match f.class.as_str() {
                    "glissando" => Mark::Glissando,
                    _ => Mark::GlissandoWavy,
                };
                if let Some((i, _)) = after(None) {
                    push_slide(&mut out, &mut taken, heads, i, Side::On, mark);
                }
                continue;
            }
            "slideUp" => (true, false),
            "slideUpWavy" => (true, true),
            "slideDown" => (false, false),
            "slideDownWavy" => (false, true),
            _ => continue,
        };
        let (left, right) = if up { (f.y1, f.y0) } else { (f.y0, f.y1) };
        let (i, side) = match (after(Some(left)), before(Some(right))) {
            (Some((_, a)), Some((i, b))) if b < a => (i, Side::Before),
            (Some((i, _)), _) => (i, Side::After),
            (None, Some((i, _))) => (i, Side::Before),
            (None, None) => continue,
        };
        let mark = match (side == Side::Before, up, wavy) {
            (false, false, false) => Mark::Fall,
            (false, false, true) => Mark::FallWavy,
            (false, true, false) => Mark::Doit,
            (false, true, true) => Mark::DoitWavy,
            (true, true, false) => Mark::Scoop,
            (true, true, true) => Mark::ScoopWavy,
            (true, false, false) => Mark::Plop,
            (true, false, true) => Mark::PlopWavy,
        };
        push_slide(&mut out, &mut taken, heads, i, side, mark);
    }
    out
}

/// Adds `mark` at head `i`, unless something surer is drawn at that side
/// of it: a line on to the next note is also one after it.
fn push_slide(
    out: &mut Vec<PrintedMark>,
    taken: &mut Vec<(usize, Side)>,
    heads: &[Head],
    i: usize,
    side: Side,
    mark: Mark,
) {
    let same = |s: Side| s == side || (s != Side::Before && side != Side::Before);
    if taken.iter().any(|&(j, s)| j == i && same(s)) {
        return;
    }
    taken.push((i, side));
    out.push(PrintedMark {
        mark,
        x: heads[i].x,
        y: heads[i].y,
    });
}

/// Whether `f` is the detector's surest guess at what is drawn there among
/// those of `found` whose class starts with `kind`: one blotted head can be
/// read as both a half and a quarter.
fn surest(f: &Found, found: &[&Found], kind: &str, sp: f64) -> bool {
    !found.iter().any(|o| {
        o.class.starts_with(kind)
            && o.score > f.score
            && (o.x() - f.x()).abs() < 0.5 * sp
            && (o.y() - f.y()).abs() < 0.35 * sp
    })
}

/// The rests among `found` (one staff's symbols) between columns `x0`
/// and `x1`.
pub fn rests(staff: &Staff, found: &[&Found], x0: u32, x1: u32) -> Vec<Rest> {
    let sp = staff.staff_space;
    let inside = |f: &&&Found| f.x() >= x0 as f64 && f.x() <= x1 as f64;
    let mut rests: Vec<Rest> = found
        .iter()
        .filter(inside)
        .filter(|f| surest(f, found, "rest", sp))
        .filter_map(|f| {
            // Each kind's usual height, in staff spaces, to tell a cue's.
            let (kind, height) = match f.class.as_str() {
                "restWhole" => (RestKind::Whole, 0.5),
                "restHalf" => (RestKind::Half, 0.5),
                "restQuarter" => (RestKind::Quarter, 2.9),
                "rest8th" => (RestKind::Eighth, 1.8),
                "rest16th" => (RestKind::Sixteenth, 2.8),
                "rest32nd" => (RestKind::ThirtySecond, 3.8),
                _ => return None,
            };
            Some(Rest {
                x: f.x(),
                y: f.y(),
                kind,
                dotted: false,
                small: f.height() < 0.8 * height * sp,
            })
        })
        .collect();
    rests.sort_by(|a, b| a.x.total_cmp(&b.x));
    for dot in found
        .iter()
        .filter(inside)
        .filter(|f| f.class == "augmentationDot")
    {
        let target = rests
            .iter_mut()
            .filter(|r| {
                let gap = dot.x() - r.x;
                gap > 0.3 * sp && gap < 2.5 * sp && (dot.y() - r.y).abs() < 2.0 * sp
            })
            .min_by(|a, b| a.x.total_cmp(&b.x).reverse());
        if let Some(rest) = target {
            rest.dotted = true;
        }
    }
    rests
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staff() -> Staff {
        Staff {
            line_ys: [100.0, 110.0, 120.0, 130.0, 140.0],
            staff_space: 10.0,
            line_thickness: 1.0,
        }
    }

    fn found(class: &str, x: f64, y: f64, w: f64, h: f64) -> Found {
        Found {
            class: class.into(),
            score: 0.9,
            x0: x - w / 2.0,
            y0: y - h / 2.0,
            x1: x + w / 2.0,
            y1: y + h / 2.0,
            text: None,
        }
    }

    #[test]
    fn a_head_read_two_ways_is_the_surer_one() {
        let page = GrayImage::from_pixel(400, 300, image::Luma([255]));
        let all = [
            found("noteheadBlack", 100.0, 135.0, 13.0, 11.0),
            Found {
                score: 0.4,
                ..found("noteheadHalf", 101.0, 136.0, 13.0, 11.0)
            },
            // A second beside it is another head.
            found("noteheadBlack", 112.0, 130.0, 13.0, 11.0),
        ];
        let all: Vec<&Found> = all.iter().collect();
        let heads = heads(&page, &staff(), &all, 0, 400);
        assert_eq!(heads.len(), 2);
        assert!(heads.iter().all(|h| h.kind == HeadKind::Filled));
    }

    #[test]
    fn heads_get_positions_accidentals_and_dots() {
        let page = GrayImage::from_pixel(400, 300, image::Luma([255]));
        let staff = staff();
        let all = [
            // F on the bottom space with a sharp; a dotted G above it.
            found("noteheadBlack", 100.0, 135.0, 13.0, 11.0),
            found("accidentalSharp", 85.0, 135.0, 8.0, 27.0),
            found("noteheadHalf", 150.0, 130.0, 13.0, 11.0),
            found("augmentationDot", 162.0, 125.0, 4.0, 4.0),
            // A cue-sized head, and a flat whose bowl marks B.
            found("noteheadBlack", 200.0, 120.0, 10.0, 8.0),
            found("accidentalFlat", 240.0, 112.0, 8.0, 24.0),
            found("noteheadBlack", 255.0, 120.0, 13.0, 11.0),
            // Outside the measure.
            found("noteheadBlack", 390.0, 120.0, 13.0, 11.0),
        ];
        let refs: Vec<&Found> = all.iter().collect();
        let heads = heads(&page, &staff, &refs, 50, 300);
        let summary: Vec<_> = heads
            .iter()
            .map(|h| (h.position, h.kind, h.accidental, h.dotted, h.small))
            .collect();
        assert_eq!(
            summary,
            [
                (1, HeadKind::Filled, Some(1), false, false),
                (2, HeadKind::Hollow, None, true, false),
                (4, HeadKind::Filled, None, false, true),
                (4, HeadKind::Filled, Some(-1), false, false),
            ]
        );
    }

    #[test]
    fn rests_by_kind_with_dots_and_cue_size() {
        let staff = staff();
        let all = [
            found("restQuarter", 100.0, 120.0, 10.0, 29.0),
            found("augmentationDot", 112.0, 125.0, 4.0, 4.0),
            found("rest8th", 150.0, 120.0, 9.0, 12.0),
        ];
        let refs: Vec<&Found> = all.iter().collect();
        let rests = rests(&staff, &refs, 0, 300);
        let summary: Vec<_> = rests.iter().map(|r| (r.kind, r.dotted, r.small)).collect();
        assert_eq!(
            summary,
            [
                (RestKind::Quarter, true, false),
                (RestKind::Eighth, false, true)
            ]
        );
    }

    #[test]
    fn barlines_found_join_those_read_only_on_the_staff() {
        let staff = staff();
        let pixels = vec![Barline {
            x0: 200,
            x1: 201,
            ..Barline::default()
        }];
        let all = [
            // Missed by the pixel test.
            found("barline", 120.0, 120.0, 2.0, 44.0),
            // The same as one the pixels found.
            found("barline", 202.0, 120.0, 2.0, 44.0),
            // The system's opening line, at the staff's start.
            found("barline", 52.0, 120.0, 2.0, 44.0),
            // The edge of a scanned page, past the staff's end: taken as
            // a barline, its column would join this staff to the next.
            found("barline", 380.0, 120.0, 2.0, 400.0),
        ];
        let barlines = with_barlines(pixels, &staff, &all, 50, 300);
        let at: Vec<u32> = barlines.iter().map(|b| b.x0).collect();
        assert_eq!(at, vec![119, 200]);
    }

    #[test]
    fn tuplet_numbers_are_the_sure_ones_one_in_a_place() {
        let staff = staff();
        let mut all = [
            found("tuplet5", 100.0, 80.0, 6.0, 9.0),
            found("tuplet3", 200.0, 80.0, 6.0, 9.0),
            found("tuplet", 200.0, 82.0, 60.0, 14.0),
            found("tuplet6", 201.0, 81.0, 6.0, 9.0),
            found("tuplet3", 250.0, 80.0, 6.0, 9.0),
            found("tuplet3", 500.0, 80.0, 6.0, 9.0),
        ];
        all[3].score = 0.6;
        all[4].score = 0.4;
        let refs: Vec<&Found> = all.iter().collect();
        let marks = tuplet_numbers(&staff, &refs, 0, 300);
        let lone = TupletNumber::lone;
        assert_eq!(marks, [lone(100.0, 80.0, 5), lone(200.0, 80.0, 3)]);
    }

    #[test]
    fn a_tuplet_number_has_the_bracket_beside_it() {
        let staff = staff();
        let all = [
            found("tuplet4", 200.0, 80.0, 8.0, 12.0),
            found("tuplet", 200.0, 80.0, 8.0, 12.0),
            found("tuplet", 148.0, 82.0, 88.0, 8.0),
            found("tuplet", 252.0, 78.0, 88.0, 8.0),
            // Another's.
            found("tuplet", 352.0, 78.0, 88.0, 8.0),
        ];
        let refs: Vec<&Found> = all.iter().collect();
        let marks = tuplet_numbers(&staff, &refs, 0, 400);
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].left, marks[0].right), (Some(104.0), Some(296.0)));
    }

    #[test]
    fn a_ratio_read_in_a_bracket_is_one_number() {
        let staff = staff();
        let mut all = vec![
            found("tuplet", 148.0, 82.0, 80.0, 8.0),
            found("tuplet", 252.0, 82.0, 80.0, 8.0),
            // The next one's, and a line too far away.
            found("tuplet", 352.0, 82.0, 80.0, 8.0),
            found("tuplet", 252.0, 182.0, 80.0, 8.0),
        ];
        let gaps = bracket_gaps(&all, 11.0);
        assert_eq!(
            gaps,
            [(188.0, 212.0, [78.0, 86.0]), (292.0, 312.0, [78.0, 86.0])]
        );
        let mut text = found(TUPLET_TEXT, 200.0, 80.0, 22.0, 12.0);
        text.text = Some("4:7".into());
        all.push(text);
        all.push(found("tuplet4", 192.0, 80.0, 6.0, 12.0));
        all.push(found("tuplet7", 208.0, 80.0, 6.0, 12.0));
        let refs: Vec<&Found> = all.iter().collect();
        let marks = tuplet_numbers(&staff, &refs, 0, 400);
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].n, marks[0].normal), (4, Some(7)));
        assert_eq!((marks[0].left, marks[0].right), (Some(108.0), Some(292.0)));
    }

    #[test]
    fn the_detector_s_own_digit_goes_before_the_reader_s() {
        let staff = staff();
        let mut text = found(TUPLET_TEXT, 200.0, 80.0, 8.0, 12.0);
        text.text = Some("5".into());
        let read = [text, found("tuplet3", 200.0, 80.0, 8.0, 12.0)];
        let numbers = |all: &[Found]| -> Vec<u8> {
            let refs: Vec<&Found> = all.iter().collect();
            tuplet_numbers(&staff, &refs, 0, 400)
                .iter()
                .map(|m| m.n)
                .collect()
        };
        assert_eq!(numbers(&read), [3]);
        assert_eq!(numbers(&read[..1]), [5]);
    }

    /// The marks read among `more`, at black heads at 100 and 200 on the
    /// middle line, as mark and place.
    fn marks_with(more: &[Found]) -> Vec<(Mark, f64)> {
        let page = GrayImage::from_pixel(400, 300, image::Luma([255]));
        let staff = staff();
        let mut all = vec![
            found("noteheadBlack", 100.0, 120.0, 12.0, 10.0),
            found("noteheadBlack", 200.0, 120.0, 12.0, 10.0),
        ];
        all.extend_from_slice(more);
        let refs: Vec<&Found> = all.iter().collect();
        let heads = heads(&page, &staff, &refs, 50, 300);
        note_marks(&staff, &refs, &heads, 50, 300)
            .iter()
            .map(|m| (m.mark, m.x))
            .collect()
    }

    #[test]
    fn a_trill_has_a_line_if_one_runs_on_from_it() {
        assert_eq!(
            marks_with(&[
                found("trill", 100.0, 80.0, 16.0, 12.0),
                found("trillLine", 140.0, 82.0, 60.0, 5.0),
                found("trill", 200.0, 80.0, 16.0, 12.0),
                found("breath", 230.0, 95.0, 5.0, 8.0),
            ]),
            [
                (Mark::TrillLine, 100.0),
                (Mark::Trill, 200.0),
                (Mark::Breath, 230.0)
            ]
        );
    }

    #[test]
    fn a_slide_is_named_by_its_direction_and_side() {
        for (class, x, y, mark, at) in [
            ("slideDown", 115.0, 126.0, Mark::Fall, 100.0),
            ("slideUp", 115.0, 114.0, Mark::Doit, 100.0),
            ("slideUpWavy", 185.0, 126.0, Mark::ScoopWavy, 200.0),
            ("slideDown", 185.0, 114.0, Mark::Plop, 200.0),
        ] {
            let slide = found(class, x, y, 14.0, 12.0);
            assert_eq!(marks_with(&[slide]), [(mark, at)]);
        }
        // Nothing beside it.
        assert_eq!(
            marks_with(&[found("slideUp", 150.0, 120.0, 14.0, 12.0)]),
            []
        );
    }

    #[test]
    fn a_scoop_can_be_before_the_accidental() {
        assert_eq!(
            marks_with(&[
                found("accidentalSharp", 186.0, 120.0, 10.0, 28.0),
                found("slideUp", 171.0, 126.0, 14.0, 12.0),
            ]),
            [(Mark::Scoop, 200.0)]
        );
    }

    #[test]
    fn of_two_lines_after_a_note_the_surer_counts() {
        let mut wavy = found("glissandoWavy", 150.0, 122.0, 80.0, 10.0);
        wavy.score = 0.5;
        assert_eq!(
            marks_with(&[wavy, found("glissando", 150.0, 122.0, 80.0, 8.0)]),
            [(Mark::Glissando, 100.0)]
        );
    }

    #[test]
    fn symbols_go_to_the_nearest_staff() {
        let upper = staff();
        let mut lower = staff();
        lower.line_ys = lower.line_ys.map(|y| y + 100.0);
        let all = [
            found("noteheadBlack", 10.0, 150.0, 13.0, 11.0),
            found("noteheadBlack", 10.0, 195.0, 13.0, 11.0),
            found("chordText", 10.0, 20.0, 40.0, 15.0),
        ];
        let split = by_staff(&all, &[&upper, &lower]);
        assert_eq!(split[0].len(), 1);
        assert_eq!(split[1].len(), 1);
    }
}
