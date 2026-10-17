//! A staff's noteheads and rests in a measure, turned into the
//! sanitizer's events: chords (heads sharing a stem), rests, and the
//! durations each could have, cheapest first.

use transcribr_ir::Rational;
use transcribr_sanitize::{RawEvent, RawEventKind, RawHead};

use crate::notes::{Head, HeadKind};
use crate::rests::{Rest, RestKind};

/// Cost of reading one more or one fewer beam/flag than counted, and of
/// a dot that was or wasn't seen.
const OTHER_BEAMS: f64 = 1.5;
const OTHER_DOT: f64 = 1.0;

/// Events in left-to-right order.
pub fn staff_events(heads: &[Head], rests: &[Rest], sp: f64) -> Vec<RawEvent> {
    let mut chords: Vec<Vec<&Head>> = Vec::new();
    for head in heads {
        let same = chords.iter_mut().find(|chord| {
            let first = chord[0];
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

    let mut events: Vec<(f64, RawEvent)> = chords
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
            let positions = chord
                .iter()
                .map(|h| RawHead {
                    position: h.position,
                    accidental: h.accidental,
                })
                .collect();
            (
                x,
                RawEvent {
                    kind: RawEventKind::Notes(positions),
                    durations,
                },
            )
        })
        .collect();

    for rest in rests {
        let (kind, base) = match rest.kind {
            RestKind::Whole => (RawEventKind::MeasureRest, Rational::WHOLE),
            RestKind::Half => (RawEventKind::Rest, Rational::HALF),
            RestKind::Quarter => (RawEventKind::Rest, Rational::QUARTER),
            RestKind::Eighth => (RawEventKind::Rest, Rational::EIGHTH),
            RestKind::Sixteenth => (RawEventKind::Rest, Rational::SIXTEENTH),
            RestKind::ThirtySecond => (RawEventKind::Rest, Rational::new(1, 32)),
        };
        events.push((
            rest.x,
            RawEvent {
                kind,
                durations: with_dots(base, rest.dotted),
            },
        ));
    }

    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    events.into_iter().map(|(_, e)| e).collect()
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
        }
    }

    #[test]
    fn heads_on_one_stem_are_one_chord() {
        let heads = [
            head(10.0, 0, 18, 0),
            head(10.0, 2, 18, 0),
            head(40.0, 4, 48, 1),
        ];
        let events = staff_events(&heads, &[], 12.0);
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
        };
        let events = staff_events(&[head(10.0, 0, 18, 0), head(40.0, 0, 48, 0)], &[rest], 12.0);
        assert_eq!(events[1].kind, RawEventKind::Rest);
        assert_eq!(events[1].durations[0].0, Rational::new(3, 8));
    }
}
