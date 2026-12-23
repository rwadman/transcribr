//! Articulations, ornaments, falls, glissandos and the like, each with the
//! note it is printed at. Most are glyphs of the music font; a fall is
//! usually a curve drawn from its note, and a glissando a line, or a row of
//! small waves, from one note to the next.

use kurbo::Point;
use transcribr_ir::Mark;
use transcribr_omr::{Head, PrintedMark, Rest};

use crate::extract::{Glyph, VectorPage};

/// What a glyph printed over or under a note, or after it, says.
fn glyph_marks(ch: char) -> &'static [Mark] {
    use Mark::*;
    match ch as u32 {
        0xE4A0 | 0xE4A1 => &[Accent],
        0xE4A2 | 0xE4A3 => &[Staccato],
        0xE4A4 | 0xE4A5 => &[Tenuto],
        0xE4A6..=0xE4AB => &[Staccatissimo],
        0xE4AC | 0xE4AD => &[Marcato],
        0xE4AE | 0xE4AF => &[Staccato, Marcato],
        0xE4B0 | 0xE4B1 => &[Staccato, Accent],
        0xE4B2 | 0xE4B3 => &[Staccato, Tenuto],
        0xE4B4 | 0xE4B5 => &[Tenuto, Accent],
        0xE4BC | 0xE4BD => &[Tenuto, Marcato],
        0xE4C0..=0xE4C9 => &[Fermata],
        0xE4CE..=0xE4D0 | 0xE4D5 => &[Breath],
        0xE4D1..=0xE4D4 => &[Caesura],
        0xE566 => &[Trill],
        0xE567 => &[Turn],
        0xE568 | 0xE569 => &[InvertedTurn],
        0xE56C => &[ShortTrill],
        0xE56D => &[Mordent],
        0xE220 => &[Tremolo1],
        0xE221 => &[Tremolo2],
        0xE222 => &[Tremolo3],
        0xE5E5 => &[Stopped],
        0xE5E7 => &[Open],
        0xE610 | 0xE611 => &[DownBow],
        0xE612 | 0xE613 => &[UpBow],
        _ => &[],
    }
}

/// A fall or the like as a glyph: whether it is wavy. Which it is, is told
/// by the side of the note it's on and whether it goes up.
pub fn slide_glyph(ch: char) -> Option<(bool, bool)> {
    // Going up, wavy.
    Some(match ch as u32 {
        0xE5D0 => (true, false),
        0xE5D1..=0xE5D3 => (true, true),
        0xE5D4..=0xE5D6 | 0xE5EC..=0xE5EE => (true, false),
        0xE5D7..=0xE5DC => (false, false),
        0xE5DD..=0xE5DF => (false, true),
        0xE5E0 => (false, false),
        _ => return None,
    })
}

/// A piece of a wavy line.
fn is_wave(ch: char) -> bool {
    matches!(ch as u32, 0xEAA0..=0xEAA8 | 0xEAAF..=0xEAB5)
}

/// A line drawn from one place to another, left to right.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    pub from: Point,
    pub to: Point,
    pub wavy: bool,
}

/// The rows of waves on the page, each as one line. (`sp` is the distance
/// between staff lines.)
pub fn wavy_lines(page: &VectorPage, sp: f64) -> Vec<Stroke> {
    let mut waves: Vec<&Glyph> = page.glyphs.iter().filter(|g| is_wave(g.ch)).collect();
    waves.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Each with its number of waves so far.
    let mut rows: Vec<(Stroke, usize)> = Vec::new();
    for g in waves {
        let width = g.width.unwrap_or(sp);
        let at = Point::new(g.x, g.y);
        let row = rows.iter_mut().find(|(r, n)| {
            // The next wave starts where this one ends, whatever the slope;
            // until there are two, only how far it is is known.
            if *n == 1 {
                (r.from.distance(at) - width).abs() < 0.3 * sp && at.x > r.from.x
            } else {
                r.to.distance(at) < 0.5 * sp
            }
        });
        match row {
            Some((r, n)) => {
                let step = at - r.from;
                r.to = at + step * (width / step.hypot().max(0.01));
                *n += 1;
            }
            None => rows.push((
                Stroke {
                    from: at,
                    to: at + kurbo::Vec2::new(width, 0.0),
                    wavy: true,
                },
                1,
            )),
        }
    }
    rows.into_iter().map(|(r, _)| r).collect()
}

/// The staff whose note or rest a mark at `x`, `y` is closest to, of a
/// measure's `heads` and `rests` on each staff: under a low note of a
/// piano's right hand, it can be nearer the left hand's staff. `None` if
/// there is none over or under it, or it is one that stands beside notes.
pub(crate) fn staff_of(
    mark: Mark,
    x: f64,
    y: f64,
    heads: &[Vec<Head>],
    rests: &[Vec<Rest>],
    sp: f64,
) -> Option<usize> {
    if matches!(mark, Mark::Breath | Mark::Caesura) {
        return None;
    }
    let near = |at: f64| (at - x).abs() < 1.2 * sp;
    let beyond = |top: f64, bottom: f64| (top - y).max(y - bottom).max(0.0);
    let to_heads = heads.iter().enumerate().flat_map(|(k, heads)| {
        heads.iter().filter(|h| near(h.x)).map(move |h| {
            let end = h.stem.map_or(h.y, |s| s.end_y as f64);
            (k, beyond(h.y.min(end), h.y.max(end)))
        })
    });
    let to_rests = rests.iter().enumerate().flat_map(|(k, rests)| {
        rests
            .iter()
            .filter(|r| mark.at_rest() && near(r.x))
            .map(move |r| (k, beyond(r.y - sp, r.y + sp)))
    });
    to_heads
        .chain(to_rests)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// The marks in a measure: `heads` are its noteheads, `next` those after
/// them on the page's staff (left edge and height), `mine` whether a mark
/// at a place is of the measure on this staff, and `end` the staff's right end.
pub(crate) fn note_marks(
    page: &VectorPage,
    heads: &[Head],
    all_heads: &[(f64, f64)],
    mine: &dyn Fn(Mark, f64, f64) -> bool,
    end: f64,
    sp: f64,
) -> Vec<PrintedMark> {
    let mut out: Vec<PrintedMark> = Vec::new();
    let middle = |g: &Glyph| match g.bounds {
        Some(b) => b.center(),
        None => Point::new(g.x + g.width.unwrap_or(0.0) / 2.0, g.y),
    };
    let waves = wavy_lines(page, sp);
    for g in &page.glyphs {
        let at = middle(g);
        for &mark in glyph_marks(g.ch) {
            if !mine(mark, at.x, at.y) {
                continue;
            }
            let right = g.x + g.width.unwrap_or(sp);
            let line =
                |w: &&Stroke| (w.from.x - right).abs() < sp && (w.from.y - g.y).abs() < 1.5 * sp;
            let mark = match mark {
                Mark::Trill if waves.iter().any(|w| line(&w)) => Mark::TrillLine,
                mark => mark,
            };
            out.push(PrintedMark {
                mark,
                x: at.x,
                y: at.y,
            });
        }
    }

    // The head a line leaves at `p`, or reaches: its edge near it.
    let half = 0.6 * sp;
    let left_from = |p: Point| {
        heads
            .iter()
            .filter(|h| {
                let gap = p.x - (h.x + half);
                gap > -0.5 * sp && gap < 2.0 * sp && (p.y - h.y).abs() < 1.3 * sp
            })
            .min_by(|a, b| {
                let far = |h: &Head| (p - Point::new(h.x + half, h.y)).hypot();
                far(a).total_cmp(&far(b))
            })
    };
    // Where a head with its left edge at `left` starts, its accidental
    // included.
    let start_of = |left: f64, y: f64| {
        page.glyphs
            .iter()
            .filter(|g| matches!(g.ch as u32, 0xE260..=0xE264))
            .filter_map(|g| g.bounds)
            .filter(|b| {
                let gap = left - b.x1;
                (-0.3 * sp..1.0 * sp).contains(&gap) && b.y0 < y && y < b.y1
            })
            .map(|b| b.x0)
            .fold(left, f64::min)
    };
    let start = |h: &Head| start_of(h.x - half, h.y);
    let reached = |p: Point| {
        heads
            .iter()
            .filter(|h| {
                let gap = start(h) - p.x;
                gap > -0.5 * sp && gap < 1.5 * sp && (p.y - h.y).abs() < 1.3 * sp
            })
            .min_by(|a, b| {
                let far = |h: &Head| (p - Point::new(start(h), h.y)).hypot();
                far(a).total_cmp(&far(b))
            })
    };
    let off = |up: bool, wavy: bool| match (up, wavy) {
        (false, false) => Mark::Fall,
        (false, true) => Mark::FallWavy,
        (true, false) => Mark::Doit,
        (true, true) => Mark::DoitWavy,
    };
    let into = |up: bool, wavy: bool| match (up, wavy) {
        (true, false) => Mark::Scoop,
        (true, true) => Mark::ScoopWavy,
        (false, false) => Mark::Plop,
        (false, true) => Mark::PlopWavy,
    };
    let mut at_head = |h: &Head, mark: Mark| {
        let mark = PrintedMark {
            mark,
            x: h.x,
            y: h.y,
        };
        if !out.contains(&mark) {
            out.push(mark);
        }
    };

    for g in &page.glyphs {
        let Some((up, wavy)) = slide_glyph(g.ch) else {
            continue;
        };
        let (at, width) = (middle(g), g.width.unwrap_or(sp));
        let (left, right) = (at.x - width / 2.0, at.x + width / 2.0);
        // Its end at the note can be anywhere along its height.
        let nearest = heads
            .iter()
            .filter(|h| (h.y - at.y).abs() < 3.5 * sp)
            .map(|h| (h, left - (h.x + half), h.x - half - right))
            .filter(|(_, after, before)| {
                (-0.5 * sp..1.5 * sp).contains(after) || (-0.5 * sp..1.5 * sp).contains(before)
            })
            .min_by(|a, b| {
                a.1.abs()
                    .min(a.2.abs())
                    .total_cmp(&b.1.abs().min(b.2.abs()))
            });
        if let Some((h, after, before)) = nearest {
            let mark = if after.abs() < before.abs() {
                off(up, wavy)
            } else {
                into(up, wavy)
            };
            at_head(h, mark);
        }
    }

    let straight = page
        .lines
        .iter()
        .filter(|l| !l.is_vertical() && !l.is_horizontal() && l.width < 0.3 * sp)
        .map(|l| {
            let (a, b) = (Point::new(l.x0, l.y0), Point::new(l.x1, l.y1));
            let (from, to) = if a.x <= b.x { (a, b) } else { (b, a) };
            Stroke {
                from,
                to,
                wavy: false,
            }
        })
        .filter(|l| l.from.distance(l.to) > 0.8 * sp);
    for line in straight.chain(waves.iter().copied()) {
        let up = line.to.y < line.from.y;
        let (from, to) = (left_from(line.from), reached(line.to));
        // On to a head (past its accidental), or to the next line of music.
        let goes_on = all_heads.iter().any(|&(x, y)| {
            (y - line.to.y).abs() < 1.5 * sp && {
                let gap = start_of(x, y) - line.to.x;
                gap > -0.5 * sp && gap < 1.5 * sp
            }
        }) || line.to.x > end - 1.5 * sp;
        let steep = (line.to.y - line.from.y).abs() > 0.4 * sp;
        match (from, to) {
            (Some(h), _) if goes_on => at_head(
                h,
                if line.wavy {
                    Mark::GlissandoWavy
                } else {
                    Mark::Glissando
                },
            ),
            (Some(h), _) if steep => at_head(h, off(up, line.wavy)),
            (None, Some(h)) if steep && line.to.x - line.from.x < 4.0 * sp => {
                at_head(h, into(up, line.wavy))
            }
            _ => {}
        }
    }

    // Falls and the like drawn as a curve with a pen.
    for f in page.fills.iter().filter(|f| f.stroked && f.curved) {
        let b = f.bounds;
        if b.height() < 0.5 * sp || b.height() > 6.0 * sp || b.width() > 6.0 * sp {
            continue;
        }
        let ends = f
            .points
            .iter()
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .zip(f.points.iter().max_by(|a, b| a.x.total_cmp(&b.x)));
        let Some((&from, &to)) = ends else {
            continue;
        };
        let up = to.y < from.y;
        // Between two notes, it is of the one it is closer to.
        let after = left_from(from).map(|h| (h, from.distance(Point::new(h.x + half, h.y))));
        let before = reached(to).map(|h| (h, to.distance(Point::new(start(h), h.y))));
        match (after, before) {
            (Some((_, a)), Some((h, b))) if b < a => at_head(h, into(up, false)),
            (Some((h, _)), _) => at_head(h, off(up, false)),
            (None, Some((h, _))) => at_head(h, into(up, false)),
            (None, None) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{Fill, Line};
    use kurbo::Rect;
    use transcribr_omr::HeadKind;

    const SP: f64 = 20.0;

    fn head(x: f64, y: f64) -> Head {
        Head {
            x,
            y,
            position: 4,
            kind: HeadKind::Filled,
            stem: None,
            beams: 0,
            maybe_beams: None,
            dotted: false,
            accidental: None,
            tied: false,
            small: false,
            cross: false,
        }
    }

    /// A glyph with its middle at `x`, `y`.
    fn glyph(ch: u32, x: f64, y: f64, width: f64, height: f64) -> Glyph {
        Glyph {
            ch: char::from_u32(ch).unwrap(),
            x: x - width / 2.0,
            y,
            size: 4.0 * SP,
            width: Some(width),
            bounds: Some(Rect::new(
                x - width / 2.0,
                y - height / 2.0,
                x + width / 2.0,
                y + height / 2.0,
            )),
        }
    }

    fn curve(from: (f64, f64), to: (f64, f64), stroked: bool) -> Fill {
        Fill {
            bounds: Rect::from_points(from, to),
            points: vec![from.into(), to.into()],
            curved: true,
            stroked,
        }
    }

    fn slant(from: (f64, f64), to: (f64, f64)) -> Line {
        Line {
            x0: from.0,
            y0: from.1,
            x1: to.0,
            y1: to.1,
            width: 2.0,
        }
    }

    /// The marks read on `page` at notes at 100 and 200, both at height
    /// 100, as mark and the note's place.
    fn read(page: VectorPage) -> Vec<(Mark, f64)> {
        let heads = [head(100.0, 100.0), head(200.0, 100.0)];
        let all = heads.clone().map(|h| (h.x - 0.6 * SP, h.y));
        note_marks(&page, &heads, &all, &|_, _, _| true, 600.0, SP)
            .iter()
            .map(|m| (m.mark, m.x))
            .collect()
    }

    #[test]
    fn a_glyph_can_be_two_marks() {
        let page = VectorPage {
            glyphs: vec![
                glyph(0xE4A2, 100.0, 60.0, 6.0, 6.0),
                glyph(0xE4B2, 200.0, 60.0, 26.0, 16.0),
            ],
            ..Default::default()
        };
        assert_eq!(
            read(page),
            [
                (Mark::Staccato, 100.0),
                (Mark::Staccato, 200.0),
                (Mark::Tenuto, 200.0)
            ]
        );
    }

    #[test]
    fn a_mark_belongs_to_the_staff_of_the_nearest_note() {
        // A low note of the upper staff, one with a stem on the lower.
        let mut low = head(100.0, 300.0);
        low.stem = Some(transcribr_omr::Stem {
            x: 112,
            end_y: 230,
            up: true,
        });
        let heads = [vec![head(100.0, 150.0)], vec![low]];
        let rest = Rest {
            x: 200.0,
            y: 140.0,
            kind: transcribr_omr::RestKind::Quarter,
            dotted: false,
            small: false,
        };
        let rests = [vec![rest], vec![]];
        let of = |mark, x, y| staff_of(mark, x, y, &heads, &rests, SP);
        assert_eq!(of(Mark::Staccato, 100.0, 175.0), Some(0));
        assert_eq!(of(Mark::Staccato, 100.0, 215.0), Some(1));
        assert_eq!(of(Mark::Fermata, 200.0, 100.0), Some(0));
        assert_eq!(of(Mark::Accent, 200.0, 100.0), None);
        assert_eq!(of(Mark::Breath, 100.0, 100.0), None);
    }

    #[test]
    fn a_curve_belongs_to_the_note_it_is_drawn_from_or_to() {
        for (from, to, mark, x) in [
            ((116.0, 102.0), (140.0, 125.0), Mark::Fall, 100.0),
            ((116.0, 98.0), (140.0, 75.0), Mark::Doit, 100.0),
            ((160.0, 125.0), (184.0, 102.0), Mark::Scoop, 200.0),
            ((160.0, 75.0), (184.0, 98.0), Mark::Plop, 200.0),
        ] {
            let page = |stroked| VectorPage {
                fills: vec![curve(from, to, stroked)],
                ..Default::default()
            };
            assert_eq!(read(page(true)), [(mark, x)]);
            // A slur isn't one.
            assert_eq!(read(page(false)), []);
        }
    }

    #[test]
    fn a_scoop_can_be_before_the_accidental() {
        let page = VectorPage {
            glyphs: vec![glyph(0xE262, 175.0, 100.0, 20.0, 55.0)],
            fills: vec![curve((133.0, 125.0), (157.0, 102.0), true)],
            ..Default::default()
        };
        assert_eq!(read(page), [(Mark::Scoop, 200.0)]);
    }

    #[test]
    fn a_line_on_to_the_next_note_is_a_glissando() {
        let on = VectorPage {
            lines: vec![slant((118.0, 104.0), (182.0, 96.0))],
            ..Default::default()
        };
        assert_eq!(read(on), [(Mark::Glissando, 100.0)]);
        let off = VectorPage {
            lines: vec![slant((118.0, 104.0), (140.0, 125.0))],
            ..Default::default()
        };
        assert_eq!(read(off), [(Mark::Fall, 100.0)]);
    }

    /// A row of waves from `x` at height `y`, each `step` after the last.
    fn waves(n: usize, x: f64, y: f64, step: (f64, f64)) -> Vec<Glyph> {
        let width = step.0.hypot(step.1);
        (0..n)
            .map(|i| Glyph {
                x: x + i as f64 * step.0,
                y: y + i as f64 * step.1,
                ..glyph(0xEAAF, 0.0, 0.0, width, 6.0)
            })
            .collect()
    }

    #[test]
    fn a_row_of_waves_is_a_wavy_line() {
        let gliss = VectorPage {
            glyphs: waves(6, 118.0, 106.0, (11.0, -2.0)),
            ..Default::default()
        };
        assert_eq!(read(gliss), [(Mark::GlissandoWavy, 100.0)]);
        let mut glyphs = waves(5, 114.0, 50.0, (11.0, 0.0));
        glyphs.push(glyph(0xE566, 100.0, 45.0, 26.0, 20.0));
        glyphs.push(glyph(0xE566, 200.0, 45.0, 26.0, 20.0));
        let trills = VectorPage {
            glyphs,
            ..Default::default()
        };
        assert_eq!(
            read(trills),
            [(Mark::TrillLine, 100.0), (Mark::Trill, 200.0)]
        );
    }
}
