//! A staff's noteheads and rests in a measure, turned into the
//! sanitizer's events: chords (heads sharing a stem), rests, and the
//! durations each could have, cheapest first.

use transcribr_ir::{Rational, Tuplet};
use transcribr_sanitize::{RawEvent, RawEventKind, RawHead};

use crate::notes::{Head, HeadKind};
use crate::rests::{Rest, RestKind};

/// Cost of reading one more or one fewer beam/flag than counted, and of
/// a dot that was or wasn't seen.
const OTHER_BEAMS: f64 = 1.5;
const OTHER_DOT: f64 = 1.0;
/// Cost of reading a note or rest as a triplet value: triplets are
/// inferred only where the measure won't add up otherwise.
const TRIPLET: f64 = 2.0;
/// Costs near a printed tuplet number: the tuplet reading becomes the
/// likely one.
const MARKED_TUPLET: f64 = 0.2;
const UNMARKED_UNDER_A_NUMBER: f64 = 2.0;

/// How far (in staff positions) a rest must sit from its usual height to
/// be read as raised or lowered for a second voice.
const DISPLACED: f64 = 2.0;
/// Chords this close (in staff spaces) with stems opposite ways sound
/// together: the staff has two voices.
const TOGETHER: f64 = 0.75;

/// Events in left-to-right order.
///
/// A tuplet number `n` printed at `tuplet_marks` makes the `n` events
/// nearest it cheap to read as `n`-tuplets (in the usual ratio, 5:4 for
/// a "5") and costly to read otherwise.
/// `middle_y` is the staff's middle line, for telling raised and lowered
/// rests (a second voice) from ones in their usual place.
pub fn staff_events(
    heads: &[Head],
    rests: &[Rest],
    tuplet_marks: &[(f64, f64, u8)],
    sp: f64,
    middle_y: f64,
) -> Vec<RawEvent> {
    staff_events_at(heads, rests, tuplet_marks, sp, middle_y)
        .into_iter()
        .map(|(_, e)| e)
        .collect()
}

/// [`staff_events`], each with its x (its leftmost head's, or its rest's,
/// centre).
pub fn staff_events_at(
    heads: &[Head],
    rests: &[Rest],
    tuplet_marks: &[(f64, f64, u8)],
    sp: f64,
    middle_y: f64,
) -> Vec<(f64, RawEvent)> {
    let mut chords: Vec<Vec<&Head>> = Vec::new();
    for head in heads {
        let same = chords.iter_mut().find(|chord| {
            let first = chord[0];
            if first.small != head.small {
                return false;
            }
            match (first.stem, head.stem) {
                (Some(a), Some(b)) => a.up == b.up && a.x.abs_diff(b.x) <= 3,
                (None, None) => (first.x - head.x).abs() < 0.5 * sp,
                _ => false,
            }
        });
        match same {
            Some(chord) => chord.push(head),
            None => chords.push(vec![head]),
        }
    }

    // Stem directions, and whether chords stemmed opposite ways sound
    // together anywhere (two voices).
    let stems: Vec<(f64, Option<bool>)> = chords
        .iter()
        .map(|chord| {
            let x = chord.iter().map(|h| h.x).fold(f64::INFINITY, f64::min);
            (x, chord[0].stem.map(|s| s.up))
        })
        .collect();
    let two_voices = stems.iter().any(|&(xa, a)| {
        a == Some(true)
            && stems
                .iter()
                .any(|&(xb, b)| b == Some(false) && (xa - xb).abs() < TOGETHER * sp)
    });
    // Rests above or below their usual place.
    let rest_voices: Vec<Option<u8>> = rests
        .iter()
        .map(|rest| {
            let usual = match rest.kind {
                RestKind::Whole => 1.5,
                RestKind::Half => 0.5,
                _ => 0.0,
            };
            let offset = (middle_y - rest.y) / (sp / 2.0) - usual;
            if offset >= DISPLACED {
                Some(1)
            } else if offset <= -DISPLACED {
                Some(2)
            } else {
                None
            }
        })
        .collect();
    // Small (cue) notes with normal ones: the cue is a voice above.
    let cued = heads.iter().any(|h| h.small) || rests.iter().any(|r| r.small);
    let mixed = cued && (heads.iter().any(|h| !h.small) || rests.iter().any(|r| !r.small));
    let rest_voices: Vec<Option<u8>> = if mixed {
        rests
            .iter()
            .map(|r| Some(if r.small { 1 } else { 2 }))
            .collect()
    } else {
        rest_voices
    };
    // Without stems sounding together, notes go against the displaced
    // rests: under a raised rest, or over a lowered one.
    let note_voice = |up: Option<bool>, small: bool| {
        if mixed {
            Some(if small { 1 } else { 2 })
        } else if two_voices {
            up.map(|up| if up { 1 } else { 2 })
        } else if rest_voices.contains(&Some(1)) && !rest_voices.contains(&Some(2)) {
            Some(2)
        } else {
            None
        }
    };

    // Each event with its x and how far it reaches up and down (heads
    // and stem; a rest's body), for finding the tuplet number beyond it.
    let mut events: Vec<(f64, (f64, f64), RawEvent)> = chords
        .into_iter()
        .map(|chord| {
            let x = chord.iter().map(|h| h.x).fold(f64::INFINITY, f64::min);
            let first = chord[0];
            let beams = chord.iter().map(|h| h.beams).max().unwrap_or(0);
            let dotted = chord.iter().any(|h| h.dotted);
            let base = match (first.kind, first.stem) {
                (HeadKind::Hollow, Some(_)) => Rational::HALF,
                (HeadKind::Hollow, None) => Rational::WHOLE,
                (HeadKind::Slash, None) => Rational::QUARTER,
                (_, _) => Rational::new(1, 4 << beams.min(4)),
            };
            let flagged = !matches!(
                (first.kind, first.stem),
                (HeadKind::Hollow, _) | (HeadKind::Slash, None)
            );
            let mut durations = with_dots(base, dotted);
            if flagged {
                if beams > 0 {
                    durations.extend(
                        with_dots(base.scaled(2, 1), dotted)
                            .into_iter()
                            .map(|(d, c)| (d, c + OTHER_BEAMS)),
                    );
                }
                if beams < 4 {
                    durations.extend(
                        with_dots(base.scaled(1, 2), dotted)
                            .into_iter()
                            .map(|(d, c)| (d, c + OTHER_BEAMS)),
                    );
                }
            }
            durations.extend(triplet(base, dotted));
            let positions = chord
                .iter()
                .map(|h| RawHead {
                    position: h.position,
                    accidental: h.accidental,
                    tied: h.tied,
                    slash: h.kind == HeadKind::Slash,
                    cross: h.cross,
                })
                .collect();
            let mut top = chord.iter().map(|h| h.y).fold(f64::INFINITY, f64::min) - 0.5 * sp;
            let mut bottom = chord.iter().map(|h| h.y).fold(f64::NEG_INFINITY, f64::max) + 0.5 * sp;
            if let Some(stem) = first.stem {
                top = top.min(stem.end_y as f64);
                bottom = bottom.max(stem.end_y as f64);
            }
            (
                x,
                (top, bottom),
                RawEvent {
                    kind: RawEventKind::Notes(positions),
                    durations,
                    voice: note_voice(first.stem.map(|s| s.up), first.small),
                    tuplet: None,
                    x: pixel(x),
                },
            )
        })
        .collect();

    for (rest, voice) in rests.iter().zip(rest_voices.iter().copied()) {
        let (kind, base) = match rest.kind {
            RestKind::Whole => (RawEventKind::MeasureRest, Rational::WHOLE),
            RestKind::Half => (RawEventKind::Rest, Rational::HALF),
            RestKind::Quarter => (RawEventKind::Rest, Rational::QUARTER),
            RestKind::Eighth => (RawEventKind::Rest, Rational::EIGHTH),
            RestKind::Sixteenth => (RawEventKind::Rest, Rational::SIXTEENTH),
            RestKind::ThirtySecond => (RawEventKind::Rest, Rational::new(1, 32)),
        };
        let mut durations = with_dots(base, rest.dotted);
        if kind == RawEventKind::Rest {
            durations.extend(triplet(base, rest.dotted));
        }
        events.push((
            rest.x,
            (rest.y - sp, rest.y + sp),
            RawEvent {
                kind,
                durations,
                voice,
                tuplet: None,
                x: pixel(rest.x),
            },
        ));
    }

    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    for &(mark, mark_y, n) in tuplet_marks {
        let m = Tuplet::usual_normal(n);
        let reach = (1.5 * n as f64).max(4.0) * sp;
        let mut nearest: Vec<usize> = (0..events.len())
            .filter(|&i| (events[i].0 - mark).abs() <= reach)
            .collect();
        nearest.sort_by(|&a, &b| {
            (events[a].0 - mark)
                .abs()
                .total_cmp(&(events[b].0 - mark).abs())
        });
        // A group needs about n notes and rests around its number (a
        // mixed group has fewer: a quarter and an eighth make a
        // triplet); a digit with too few, or off to one side of them, is
        // something else, such as the 7 of a chord symbol.
        nearest.truncate(n as usize);
        let needed = if n <= 3 { 2 } else { n as usize - 1 };
        let (lo, hi) = nearest
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &i| {
                (lo.min(events[i].0), hi.max(events[i].0))
            });
        // It sits just beyond their stems, beam or heads.
        let close = nearest
            .iter()
            .filter(|&&i| {
                let (top, bottom) = events[i].1;
                (top - mark_y).max(mark_y - bottom).max(0.0) <= 2.5 * sp
            })
            .count();
        if nearest.len() < needed
            || mark < lo - sp
            || mark > hi + 2.0 * sp
            || 2 * close < nearest.len()
        {
            continue;
        }
        for &i in &nearest {
            let event = &mut events[i].2;
            if event.kind == RawEventKind::MeasureRest {
                continue;
            }
            event.tuplet = Some((n, m));
            // The plain readings, then each also as the printed tuplet.
            let plain: Vec<(Rational, f64)> = event
                .durations
                .iter()
                .filter(|(d, _)| d.den() & (d.den() - 1) == 0)
                .copied()
                .collect();
            event.durations = plain
                .iter()
                .map(|&(d, c)| (d, c + UNMARKED_UNDER_A_NUMBER))
                .chain(
                    plain
                        .iter()
                        .map(|&(d, c)| (d.scaled(m as i64, n as i64), c + MARKED_TUPLET)),
                )
                .collect();
        }
    }
    events.into_iter().map(|(x, _, e)| (x, e)).collect()
}

/// A column on the page.
fn pixel(x: f64) -> u32 {
    x.max(0.0).round() as u32
}

/// The value as a triplet note (two thirds of it), for an undotted half
/// note or shorter.
fn triplet(base: Rational, dotted: bool) -> Option<(Rational, f64)> {
    (!dotted && base <= Rational::HALF).then(|| (base.scaled(2, 3), TRIPLET))
}

/// The duration as read (dotted or not), then the other reading at a
/// cost.
fn with_dots(base: Rational, dotted: bool) -> Vec<(Rational, f64)> {
    let dot = base.scaled(3, 2);
    if dotted {
        vec![(dot, 0.0), (base, OTHER_DOT)]
    } else {
        vec![(base, 0.0), (dot, OTHER_DOT)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Stem;

    fn head(x: f64, position: i32, stem_x: u32, beams: u8) -> Head {
        Head {
            x,
            y: 0.0,
            position,
            kind: HeadKind::Filled,
            stem: Some(Stem {
                x: stem_x,
                end_y: 0,
                up: true,
            }),
            beams,
            dotted: false,
            accidental: None,
            tied: false,
            small: false,
            cross: false,
        }
    }

    #[test]
    fn heads_on_one_stem_are_one_chord() {
        let heads = [
            head(10.0, 0, 18, 0),
            head(10.0, 2, 18, 0),
            head(40.0, 4, 48, 1),
        ];
        let events = staff_events(&heads, &[], &[], 12.0, 0.0);
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].kind,
            RawEventKind::Notes(vec![RawHead::plain(0), RawHead::plain(2)])
        );
        assert_eq!(events[0].durations[0].0, Rational::QUARTER);
        assert_eq!(events[1].durations[0].0, Rational::EIGHTH);
    }

    #[test]
    fn rests_take_their_place_in_order() {
        let rest = Rest {
            x: 25.0,
            y: 0.0,
            kind: RestKind::Quarter,
            dotted: true,
            small: false,
        };
        let events = staff_events(
            &[head(10.0, 0, 18, 0), head(40.0, 0, 48, 0)],
            &[rest],
            &[],
            12.0,
            0.0,
        );
        assert_eq!(events[1].kind, RawEventKind::Rest);
        assert_eq!(events[1].durations[0].0, Rational::new(3, 8));
    }

    #[test]
    fn opposite_stems_together_give_voice_hints() {
        let mut down = head(10.0, 0, 9, 0);
        down.stem = Some(Stem {
            x: 9,
            end_y: 0,
            up: false,
        });
        let lowered = Rest {
            x: 40.0,
            y: 30.0,
            kind: RestKind::Quarter,
            dotted: false,
            small: false,
        };
        let events = staff_events(&[head(10.0, 6, 18, 0), down], &[lowered], &[], 12.0, 0.0);
        let voices: Vec<_> = events.iter().map(|e| e.voice).collect();
        assert_eq!(voices, [Some(1), Some(2), Some(2)]);
    }

    #[test]
    fn a_single_melody_has_no_voice_hints() {
        let mut down = head(40.0, 8, 39, 0);
        down.stem = Some(Stem {
            x: 39,
            end_y: 0,
            up: false,
        });
        let events = staff_events(&[head(10.0, 0, 18, 0), down], &[], &[], 12.0, 0.0);
        assert!(events.iter().all(|e| e.voice.is_none()));
    }

    #[test]
    fn small_cue_notes_are_a_voice_above_the_others() {
        let mut cue = head(10.0, 9, 18, 0);
        cue.small = true;
        let slash = Head {
            kind: HeadKind::Slash,
            stem: None,
            ..head(10.0, 4, 0, 0)
        };
        let events = staff_events(&[cue, slash], &[], &[], 12.0, 0.0);
        let mut voices: Vec<_> = events.iter().map(|e| e.voice).collect();
        voices.sort();
        assert_eq!(voices, [Some(1), Some(2)]);
    }
}
