//! A staff's noteheads and rests in a measure, turned into the
//! sanitizer's events: chords (heads sharing a stem), rests, and the
//! durations each could have, cheapest first.

use transcribr_ir::{Mark, Rational, Tuplet};
use transcribr_sanitize::{lengths_like_plain, RawEvent, RawEventKind, RawHead};

use crate::notes::{Head, HeadKind};
use crate::rests::{Rest, RestKind};

/// Cost of reading one more or one fewer beam/flag than counted, and of
/// the number of them the ink suggests where the detector saw another.
const OTHER_BEAMS: f64 = 2.0;
const DOUBTED_BEAMS: f64 = 0.7;
/// Cost of taking a dot that was seen for something else, and of one that
/// wasn't seen: they are easily made out, and a measure must not be filled
/// up with dots that aren't there.
const NOT_A_DOT: f64 = 2.0;
const UNSEEN_DOT: f64 = 3.0;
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

/// A mark printed at a note or rest (an articulation, an ornament, a
/// slide): `x` and `y` are its middle, or for one drawn from or to a note
/// (a fall, a glissando), that note's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintedMark {
    pub mark: Mark,
    pub x: f64,
    pub y: f64,
}

/// A tuplet number: its middle, and how far the bracket on either side
/// of it reaches, where there is one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TupletNumber {
    pub x: f64,
    pub y: f64,
    pub n: u8,
    /// In the time of how many, where that is printed too ("4:7") and read
    /// along with `n`.
    pub normal: Option<u8>,
    pub left: Option<f64>,
    pub right: Option<f64>,
}

impl TupletNumber {
    /// One with no bracket.
    pub fn lone(x: f64, y: f64, n: u8) -> TupletNumber {
        TupletNumber {
            x,
            y,
            n,
            normal: None,
            left: None,
            right: None,
        }
    }

    /// Where its bracket begins and ends; if only one side of it was
    /// found, the other is taken to be as long.
    fn bracket(&self) -> Option<(f64, f64)> {
        match (self.left, self.right) {
            (None, None) => None,
            (left, right) => Some((
                left.unwrap_or_else(|| 2.0 * self.x - right.unwrap_or(self.x)),
                right.unwrap_or_else(|| 2.0 * self.x - left.unwrap_or(self.x)),
            )),
        }
    }
}

/// Events in left-to-right order.
///
/// A tuplet number `n` in `tuplet_marks` makes the events under its
/// bracket, or without one the `n` nearest it, cheap to read as `n`-tuplets (in the usual ratio, 5:4 for
/// a "5", or the one printed, 4:7) and costly to read otherwise.
/// `middle_y` is the staff's middle line, for telling raised and lowered
/// rests (a second voice) from ones in their usual place.
pub fn staff_events(
    heads: &[Head],
    rests: &[Rest],
    tuplet_marks: &[TupletNumber],
    sp: f64,
    middle_y: f64,
) -> Vec<RawEvent> {
    staff_events_at(heads, rests, tuplet_marks, &[], sp, middle_y)
        .into_iter()
        .map(|(_, e)| e)
        .collect()
}

/// [`staff_events`], each with its x (its leftmost head's, or its rest's,
/// centre), and with the `marks` printed at them.
pub fn staff_events_at(
    heads: &[Head],
    rests: &[Rest],
    tuplet_marks: &[TupletNumber],
    marks: &[PrintedMark],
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
                // One more or fewer than counted, or what else there are
                // signs of.
                let maybe = chord.iter().find_map(|h| h.maybe_beams);
                for other in 0..=4u8 {
                    let cost = if maybe.is_some_and(|m| m.min(4) == other) {
                        DOUBTED_BEAMS
                    } else if other.abs_diff(beams.min(4)) == 1 {
                        OTHER_BEAMS
                    } else {
                        continue;
                    };
                    if other == beams {
                        continue;
                    }
                    durations.extend(
                        with_dots(Rational::new(1, 4 << other), dotted)
                            .into_iter()
                            .map(|(d, c)| (d, c + cost)),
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
                    marks: Vec::new(),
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
                marks: Vec::new(),
            },
        ));
    }

    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (number, m) in ratios(tuplet_marks, sp) {
        let (mark, mark_y, n) = (number.x, number.y, number.n);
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
        // It sits just beyond their stems, beam or heads, or, where those
        // end inside the staff, just outside it.
        let close = nearest
            .iter()
            .filter(|&&i| {
                let (top, bottom) = events[i].1;
                let beyond = |top: f64, bottom: f64| (top - mark_y).max(mark_y - bottom).max(0.0);
                let (staff_top, staff_bottom) = (middle_y - 2.0 * sp, middle_y + 2.0 * sp);
                beyond(top, bottom) <= 2.5 * sp
                    || beyond(top.min(staff_top), bottom.max(staff_bottom)) <= 2.0 * sp
            })
            .count();
        let group = |x0: f64, x1: f64| -> Vec<usize> {
            let under = x0 - 0.8 * sp..=x1 + 0.8 * sp;
            (0..events.len())
                .filter(|&i| under.contains(&events[i].0))
                .collect()
        };
        let bracketed = number.bracket().map(|(x0, x1)| group(x0, x1));
        if let Some(under) = bracketed.filter(|under| under.len() >= 2) {
            nearest = under;
        } else if nearest.len() < needed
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
                .collect();
            // The solver adds those that are as long as dotted notes.
            if !lengths_like_plain((n, m)) {
                event.durations.extend(
                    plain
                        .iter()
                        .map(|&(d, c)| (d.scaled(m as i64, n as i64), c + MARKED_TUPLET)),
                );
            }
        }
    }
    for mark in marks {
        if let Some(i) = event_of(mark, &events, sp) {
            let at = &mut events[i].2.marks;
            if !at.contains(&mark.mark) {
                at.push(mark.mark);
            }
        }
    }
    events.into_iter().map(|(x, _, e)| (x, e)).collect()
}

/// Where each tuplet number is printed, and its ratio: the usual one, or
/// where two numbers are side by side with a colon between them (4:7),
/// theirs. Numbers of separate tuplets are much further apart.
fn ratios(tuplet_marks: &[TupletNumber], sp: f64) -> Vec<(TupletNumber, u8)> {
    let mut all = Vec::new();
    let mut i = 0;
    while let Some(&first) = tuplet_marks.get(i) {
        i += 1;
        if let Some(normal) = first.normal {
            all.push((first, normal));
            continue;
        }
        let second = tuplet_marks.get(i).filter(|second| {
            (second.x - first.x).abs() <= 2.0 * sp
                && (second.y - first.y).abs() < 0.6 * sp
                && second.n != first.n
                && second.n > 1
                && second.normal.is_none()
        });
        if let Some(second) = second {
            i += 1;
            let whole = TupletNumber {
                x: (first.x + second.x) / 2.0,
                right: second.right,
                ..first
            };
            all.push((whole, second.n));
        } else {
            all.push((first, Tuplet::usual_normal(first.n)));
        }
    }
    all
}

/// Which of `events` (x, how far up and down it reaches, event) `mark` is
/// printed at.
fn event_of(mark: &PrintedMark, events: &[(f64, (f64, f64), RawEvent)], sp: f64) -> Option<usize> {
    let can_have = |e: &RawEvent| {
        mark.mark.at_rest() || !matches!(e.kind, RawEventKind::Rest | RawEventKind::MeasureRest)
    };
    if matches!(mark.mark, Mark::Breath | Mark::Caesura) {
        // After the note it follows.
        return events.iter().rposition(|e| e.0 < mark.x);
    }
    // Over or under its note, or at its stem's end, at most a head's width
    // to the side. Of two voices' notes, the one whose own end it is at.
    let reach = if mark.mark == Mark::Fermata { 1.6 } else { 1.2 };
    events
        .iter()
        .enumerate()
        .filter(|(_, (x, _, e))| can_have(e) && (x - mark.x).abs() < reach * sp)
        .map(|(i, &(x, (top, bottom), _))| {
            let beyond = (top - mark.y).max(mark.y - bottom).max(0.0);
            (i, (x - mark.x).abs() + 0.5 * beyond)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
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
        vec![(dot, 0.0), (base, NOT_A_DOT)]
    } else {
        vec![(base, 0.0), (dot, UNSEEN_DOT)]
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
            maybe_beams: None,
            dotted: false,
            accidental: None,
            tied: false,
            small: false,
            cross: false,
        }
    }

    #[test]
    fn numbers_side_by_side_are_a_ratio() {
        let lone = |x, n| TupletNumber::lone(x, 5.0, n);
        let marks = [
            lone(100.0, 4),
            lone(116.0, 7),
            lone(200.0, 3),
            lone(245.0, 3),
        ];
        assert_eq!(
            ratios(&marks, 12.0),
            [
                (lone(108.0, 4), 7),
                (lone(200.0, 3), 2),
                (lone(245.0, 3), 2)
            ]
        );
    }

    #[test]
    fn a_number_can_be_just_outside_the_staff() {
        // Three notes above the staff (its middle line at 100), their
        // stems ending inside it, and a "3" below it.
        let heads: Vec<Head> = [100.0, 130.0, 160.0]
            .iter()
            .map(|&x| Head {
                y: 60.0,
                stem: Some(Stem {
                    x: x as u32 - 6,
                    end_y: 100,
                    up: false,
                }),
                ..head(x, 10, 0, 1)
            })
            .collect();
        let under = |y: f64| {
            let number = TupletNumber::lone(130.0, y, 3);
            let events = staff_events(&heads, &[], &[number], 12.0, 100.0);
            events.iter().all(|e| e.tuplet == Some((3, 2)))
        };
        assert!(under(140.0));
        assert!(!under(155.0));
    }

    #[test]
    fn a_bracket_tells_which_notes_its_number_is_for() {
        // Four notes spread over a bar, and one after the bracket.
        let xs = [100.0, 220.0, 340.0, 460.0, 520.0];
        let heads: Vec<Head> = xs.iter().map(|&x| head(x, 4, x as u32 + 6, 0)).collect();
        let under = |number: TupletNumber| -> Vec<bool> {
            let events = staff_events(&heads, &[], &[number], 12.0, 0.0);
            events.iter().map(|e| e.tuplet == Some((4, 3))).collect()
        };
        let number = TupletNumber {
            left: Some(95.0),
            right: Some(466.0),
            ..TupletNumber::lone(280.0, -30.0, 4)
        };
        assert_eq!(under(number), [true, true, true, true, false]);
        // One side of it is enough.
        let half = TupletNumber {
            right: None,
            ..number
        };
        assert_eq!(under(half), [true, true, true, true, false]);
        // With none, the outer notes are too far off to be sure.
        assert_eq!(under(TupletNumber::lone(280.0, -30.0, 4)), [false; 5]);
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
    fn marks_go_to_the_notes_they_are_printed_at() {
        // Two voices' notes together, then a rest and a note.
        let stemmed = |x, y, up: bool| {
            let mut h = head(x, 0, if up { x as u32 + 8 } else { x as u32 - 8 }, 0);
            h.y = y;
            h.stem.as_mut().unwrap().up = up;
            h.stem.as_mut().unwrap().end_y = if up { y as u32 - 40 } else { y as u32 + 40 };
            h
        };
        let heads = [
            stemmed(20.0, 100.0, true),
            stemmed(20.0, 120.0, false),
            stemmed(100.0, 100.0, true),
        ];
        let rest = Rest {
            x: 60.0,
            y: 110.0,
            kind: RestKind::Quarter,
            dotted: false,
            small: false,
        };
        let at = |mark, x, y| PrintedMark { mark, x, y };
        let marks = [
            at(Mark::Accent, 21.0, 50.0),
            at(Mark::Staccato, 19.0, 172.0),
            at(Mark::Fermata, 61.0, 60.0),
            // Nothing there to accent.
            at(Mark::Accent, 61.0, 60.0),
            at(Mark::Fall, 100.0, 100.0),
            at(Mark::Breath, 125.0, 60.0),
        ];
        let events = staff_events_at(&heads, &[rest], &[], &marks, 12.0, 110.0);
        let read: Vec<&[Mark]> = events.iter().map(|(_, e)| e.marks.as_slice()).collect();
        assert_eq!(
            read,
            [
                &[Mark::Accent][..],
                &[Mark::Staccato],
                &[Mark::Fermata],
                &[Mark::Fall, Mark::Breath]
            ]
        );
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
