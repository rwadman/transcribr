//! The chord symbols, dynamics, hairpins, rehearsal and tempo marks and
//! text of a review session, as a person sees and changes them: each at a place in
//! its bar, a hairpin as one thing from where it starts to where it ends
//! (in that bar or a later one).
//!
//! The session keeps them as they were read ([`RawMarking`]), a hairpin's
//! two ends apart. A marking someone placed has its exact offset; one
//! that was read, and left alone, still follows the notes it was printed
//! at if another reading is chosen.

use serde::{Deserialize, Serialize};
use transcribr_ir::{MeasureAttributes, Rational};

use crate::session::{notes, Place};
use crate::{ChoiceError, Fraction, RawChord, RawMarking, RawMarkingKind, Session, SessionPart};

/// A marking of a bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marking {
    /// Where it is, from the start of the bar.
    pub offset: Fraction,
    /// Under the staff rather than over it.
    #[serde(default)]
    pub below: bool,
    #[serde(flatten)]
    pub kind: MarkingKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkingKind {
    /// "p", "mf", "sfz", …
    Dynamic {
        text: String,
    },
    /// From the marking's place to `to` in measure `to_measure` of the
    /// part: this one or a later one, up to its very end.
    Hairpin {
        crescendo: bool,
        to_measure: usize,
        to: Fraction,
    },
    Rehearsal {
        text: String,
    },
    /// Beats a minute of a note value (`beat_den`: 4 for quarters).
    Tempo {
        beat_den: u32,
        dotted: bool,
        per_minute: u32,
    },
    /// Any other text.
    Words {
        text: String,
    },
    /// A chord symbol: "Cm7", "F♯7(♭9)/A♯", "N.C.".
    Chord {
        text: String,
    },
}

/// What there is to show and change in a bar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BarMarkings {
    /// In order of place. A hairpin is listed in the bar it starts in.
    pub markings: Vec<Marking>,
    /// The measures where hairpins start that run into this one.
    pub hairpins_from: Vec<usize>,
    /// Places to put something: the beats, and where notes start.
    pub places: Vec<Fraction>,
    /// The note value of a beat (4: quarters).
    pub beat_den: u32,
}

/// One end of a hairpin: a place in a measure, and which of the measure's
/// markings it is (none yet, if it has been moved or made up).
#[derive(Clone, Copy, Debug)]
struct End {
    measure: usize,
    offset: Rational,
    raw: Option<usize>,
}

impl End {
    fn at(&self) -> (usize, Rational) {
        (self.measure, self.offset)
    }

    fn is(&self, measure: usize, raw: usize) -> bool {
        self.measure == measure && self.raw == Some(raw)
    }
}

#[derive(Clone, Copy, Debug)]
struct Hairpin {
    crescendo: bool,
    below: bool,
    start: End,
    stop: End,
}

/// Where a listed marking comes from.
enum Source {
    Raw(usize),
    Hairpin(Hairpin),
    Chord(usize),
}

pub(crate) fn is_wedge(marking: &RawMarking) -> bool {
    matches!(
        marking.kind,
        RawMarkingKind::WedgeStart { .. } | RawMarkingKind::WedgeStop
    )
}

/// `kind` at exactly `offset`.
fn placed(kind: RawMarkingKind, offset: Rational, below: bool) -> RawMarking {
    RawMarking {
        kind,
        before: 0,
        before_upper: 0,
        at: 0.0,
        past: 0.0,
        offset: Some(Fraction::of(offset)),
        below,
    }
}

impl SessionPart {
    fn length(&self, measure: usize) -> Rational {
        self.measures[measure]
            .length
            .to_rational()
            .unwrap_or(Rational::WHOLE)
    }

    /// Where things stand in a measure, by the reading it plays.
    fn place(&self, measure: usize) -> Place {
        let length = self.length(measure);
        let attributes = MeasureAttributes::default();
        let reading = self.reading(measure);
        Place::of(
            &notes(reading, length, attributes).0,
            length,
            &reading.missed,
        )
    }

    /// The part's hairpins, paired as [`Session::score`] pairs them: one
    /// that starts inside another ends that one, and what isn't paired
    /// isn't there.
    fn hairpins(&self) -> Vec<Hairpin> {
        let mut out = Vec::new();
        let mut open: Option<Hairpin> = None;
        for (measure, m) in self.measures.iter().enumerate() {
            if !m.markings.iter().any(is_wedge) {
                continue;
            }
            for (offset, raw, marking) in self.place(measure).in_order(&m.markings) {
                let here = End {
                    measure,
                    offset,
                    raw: Some(raw),
                };
                match marking.kind {
                    RawMarkingKind::WedgeStart { crescendo } => {
                        out.extend(open.take().map(|h| Hairpin {
                            stop: End { raw: None, ..here },
                            ..h
                        }));
                        open = Some(Hairpin {
                            crescendo,
                            below: marking.below,
                            start: here,
                            stop: here,
                        });
                    }
                    RawMarkingKind::WedgeStop => {
                        out.extend(open.take().map(|h| Hairpin { stop: here, ..h }));
                    }
                    _ => {}
                }
            }
        }
        out.retain(|h| h.start.at() < h.stop.at());
        out
    }

    /// The markings of a measure, each with where it comes from.
    fn listed(&self, measure: usize, hairpins: &[Hairpin]) -> Vec<(Marking, Source)> {
        let raw = &self.measures[measure].markings;
        let mut out: Vec<(Rational, Marking, Source)> = Vec::new();
        for (offset, index, marking) in self.place(measure).in_order(raw) {
            let kind = match &marking.kind {
                RawMarkingKind::Dynamic(text) => MarkingKind::Dynamic { text: text.clone() },
                RawMarkingKind::Rehearsal(text) => MarkingKind::Rehearsal { text: text.clone() },
                RawMarkingKind::Words(text) => MarkingKind::Words { text: text.clone() },
                &RawMarkingKind::Tempo {
                    beat_den,
                    dotted,
                    per_minute,
                } => MarkingKind::Tempo {
                    beat_den,
                    dotted,
                    per_minute,
                },
                RawMarkingKind::WedgeStart { .. } | RawMarkingKind::WedgeStop => continue,
            };
            let marking = Marking {
                offset: Fraction::of(offset),
                below: marking.below,
                kind,
            };
            out.push((offset, marking, Source::Raw(index)));
        }
        for h in hairpins.iter().filter(|h| h.start.measure == measure) {
            let marking = Marking {
                offset: Fraction::of(h.start.offset),
                below: h.below,
                kind: MarkingKind::Hairpin {
                    crescendo: h.crescendo,
                    to_measure: h.stop.measure,
                    to: Fraction::of(h.stop.offset),
                },
            };
            out.push((h.start.offset, marking, Source::Hairpin(*h)));
        }
        // One that can't be made out isn't in the score, nor here.
        let place = self.place(measure);
        for (index, chord) in self.measures[measure].chords.iter().enumerate() {
            if crate::chords::parse(&chord.text).is_none() {
                continue;
            }
            let offset = place.chord(chord);
            let marking = Marking {
                offset: Fraction::of(offset),
                below: false,
                kind: MarkingKind::Chord {
                    text: chord.text.clone(),
                },
            };
            out.push((offset, marking, Source::Chord(index)));
        }
        out.sort_by_key(|(offset, ..)| *offset);
        out.into_iter().map(|(_, m, s)| (m, s)).collect()
    }

    /// Why `marking` can't be put in `measure`, if it can't.
    fn check_marking(&self, measure: usize, marking: &Marking) -> Result<(), &'static str> {
        let within = |f: Fraction| f.to_offset().filter(|_| f.den <= 4096);
        let start = within(marking.offset)
            .filter(|&o| o < self.length(measure))
            .ok_or("its place isn't in the bar")?;
        let text = |t: &str| {
            if t.trim().is_empty() {
                Err("it has no text")
            } else if t.chars().any(char::is_control) || t.chars().count() > 200 {
                Err("its text can't be written")
            } else {
                Ok(())
            }
        };
        match &marking.kind {
            MarkingKind::Dynamic { text: t } => text(t),
            MarkingKind::Rehearsal { text: t } | MarkingKind::Words { text: t } => text(t),
            MarkingKind::Chord { text: t } => {
                text(t)?;
                crate::chords::parse(t)
                    .map(|_| ())
                    .ok_or("it isn't a chord symbol")
            }
            MarkingKind::Tempo {
                beat_den,
                per_minute,
                ..
            } => {
                if !beat_den.is_power_of_two() || *beat_den > 64 {
                    Err("its beat isn't a note value")
                } else if !(1..=999).contains(per_minute) {
                    Err("its tempo has to be from 1 to 999")
                } else {
                    Ok(())
                }
            }
            &MarkingKind::Hairpin { to_measure, to, .. } => {
                if to_measure >= self.measures.len() {
                    return Err("it ends in a bar that isn't there");
                }
                let stop = within(to)
                    .filter(|&o| o <= self.length(to_measure))
                    .ok_or("its end isn't in the bar")?;
                if (to_measure, stop) <= (measure, start) {
                    return Err("it ends before it starts");
                }
                Ok(())
            }
        }
    }
}

impl Session {
    fn part_with(&self, part: usize, measure: usize) -> Result<&SessionPart, ChoiceError> {
        let p = self.parts.get(part).ok_or(ChoiceError::NoPart(part))?;
        if measure >= p.measures.len() {
            return Err(ChoiceError::NoMeasure { part, measure });
        }
        Ok(p)
    }

    /// The chord symbols, dynamics, hairpins, rehearsal and tempo marks
    /// and text of a measure.
    pub fn markings(&self, part: usize, measure: usize) -> Result<BarMarkings, ChoiceError> {
        let p = self.part_with(part, measure)?;
        let hairpins = p.hairpins();
        let beat_den = p.measures[..=measure]
            .iter()
            .rev()
            .find_map(|m| m.attributes.time)
            .map_or(4, |(_, beat_type)| u32::from(beat_type).max(1));
        let length = p.length(measure);
        let mut places: Vec<Rational> = (0..)
            .map(|beat| Rational::new(beat, i64::from(beat_den)))
            .take_while(|&o| o < length)
            .collect();
        let (notes, _) = notes(p.reading(measure), length, MeasureAttributes::default());
        for voice in notes.voices() {
            let mut at = Rational::ZERO;
            for event in voice.events() {
                places.push(at);
                at = at + event.duration();
            }
        }
        places.sort();
        places.dedup();
        Ok(BarMarkings {
            markings: p
                .listed(measure, &hairpins)
                .into_iter()
                .map(|(m, _)| m)
                .collect(),
            hairpins_from: hairpins
                .iter()
                .filter(|h| h.start.measure < measure && h.stop.at() > (measure, Rational::ZERO))
                .map(|h| h.start.measure)
                .collect(),
            places: places.into_iter().map(Fraction::of).collect(),
            beat_den,
        })
    }

    /// Replaces a measure's markings with `markings`. Hairpins that start
    /// in other measures stay, but only one can be open at a time: where
    /// two would overlap, the earlier one ends where the later one starts.
    pub fn set_markings(
        &mut self,
        part: usize,
        measure: usize,
        markings: &[Marking],
    ) -> Result<(), ChoiceError> {
        let p = self.part_with(part, measure)?;
        for marking in markings {
            p.check_marking(measure, marking)
                .map_err(|reason| ChoiceError::Unmarkable {
                    part,
                    measure,
                    reason,
                })?;
        }
        let mut hairpins = p.hairpins();
        // What hasn't changed stays as it was read.
        let mut before = p.listed(measure, &hairpins);
        if before.iter().map(|(m, _)| m).eq(markings) {
            return Ok(());
        }
        hairpins.retain(|h| h.start.measure != measure);
        let mut others: Vec<RawMarking> = Vec::new();
        // Chord symbols that aren't listed stay too.
        let mut chords: Vec<RawChord> = p.measures[measure]
            .chords
            .iter()
            .filter(|c| crate::chords::parse(&c.text).is_none())
            .cloned()
            .collect();
        for marking in markings {
            let unchanged = before
                .iter()
                .position(|(m, _)| m == marking)
                .map(|i| before.remove(i).1);
            let offset = marking.offset.to_offset().unwrap_or(Rational::ZERO);
            let kind = match (&marking.kind, unchanged) {
                (_, Some(Source::Raw(i))) => {
                    others.push(p.measures[measure].markings[i].clone());
                    continue;
                }
                (_, Some(Source::Hairpin(h))) => {
                    hairpins.push(h);
                    continue;
                }
                (_, Some(Source::Chord(i))) => {
                    chords.push(p.measures[measure].chords[i].clone());
                    continue;
                }
                (MarkingKind::Chord { text }, None) => {
                    chords.push(RawChord {
                        text: text.trim().to_string(),
                        offset: Some(Fraction::of(offset)),
                        ..Default::default()
                    });
                    continue;
                }
                (
                    &MarkingKind::Hairpin {
                        crescendo,
                        to_measure,
                        to,
                    },
                    None,
                ) => {
                    hairpins.push(Hairpin {
                        crescendo,
                        below: marking.below,
                        start: End {
                            measure,
                            offset,
                            raw: None,
                        },
                        stop: End {
                            measure: to_measure,
                            offset: to.to_offset().unwrap_or(Rational::ZERO),
                            raw: None,
                        },
                    });
                    continue;
                }
                (MarkingKind::Dynamic { text }, None) => {
                    RawMarkingKind::Dynamic(text.trim().to_string())
                }
                (MarkingKind::Rehearsal { text }, None) => {
                    RawMarkingKind::Rehearsal(text.trim().to_string())
                }
                (MarkingKind::Words { text }, None) => {
                    RawMarkingKind::Words(text.trim().to_string())
                }
                (
                    &MarkingKind::Tempo {
                        beat_den,
                        dotted,
                        per_minute,
                    },
                    None,
                ) => RawMarkingKind::Tempo {
                    beat_den,
                    dotted,
                    per_minute,
                },
            };
            others.push(placed(kind, offset, marking.below));
        }

        hairpins.sort_by_key(|h| h.start.at());
        for i in 1..hairpins.len() {
            let next = hairpins[i].start;
            if hairpins[i - 1].stop.at() > next.at() {
                hairpins[i - 1].stop = End { raw: None, ..next };
            }
        }
        hairpins.retain(|h| h.start.at() < h.stop.at());

        for (at, m) in self.parts[part].measures.iter_mut().enumerate() {
            let mut now: Vec<RawMarking> = m
                .markings
                .iter()
                .enumerate()
                .filter(|(i, raw)| {
                    if is_wedge(raw) {
                        hairpins
                            .iter()
                            .any(|h| h.start.is(at, *i) || h.stop.is(at, *i))
                    } else {
                        at != measure
                    }
                })
                .map(|(_, raw)| raw.clone())
                .collect();
            for h in &hairpins {
                if h.start.measure == at && h.start.raw.is_none() {
                    let kind = RawMarkingKind::WedgeStart {
                        crescendo: h.crescendo,
                    };
                    now.push(placed(kind, h.start.offset, h.below));
                }
                if h.stop.measure == at && h.stop.raw.is_none() {
                    now.push(placed(RawMarkingKind::WedgeStop, h.stop.offset, h.below));
                }
            }
            if at == measure {
                now.append(&mut others);
                if chords != m.chords {
                    m.chords = std::mem::take(&mut chords);
                    m.marked_by_hand = true;
                }
            }
            if now != m.markings {
                m.markings = now;
                m.marked_by_hand = true;
            }
        }
        Ok(())
    }

    /// The markings of a measure for showing it alone: a hairpin from
    /// before it starts with it, and one that goes on ends with it.
    pub fn markings_alone(&self, part: usize, measure: usize) -> Vec<RawMarking> {
        let Ok(p) = self.part_with(part, measure) else {
            return Vec::new();
        };
        let raw = &p.measures[measure].markings;
        let mut out: Vec<RawMarking> = raw.iter().filter(|m| !is_wedge(m)).cloned().collect();
        for h in p.hairpins() {
            if h.start.measure > measure || h.stop.at() <= (measure, Rational::ZERO) {
                continue;
            }
            let end = |end: End, kind: RawMarkingKind, cut: Rational| {
                if end.measure != measure {
                    placed(kind, cut, h.below)
                } else if let Some(i) = end.raw {
                    raw[i].clone()
                } else {
                    placed(kind, end.offset, h.below)
                }
            };
            let start = RawMarkingKind::WedgeStart {
                crescendo: h.crescendo,
            };
            out.push(end(h.start, start, Rational::ZERO));
            out.push(end(h.stop, RawMarkingKind::WedgeStop, p.length(measure)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arb::arb_page;
    use crate::{
        Bounds, RawClef, RawEvent, RawEventKind, RawHead, RawMeasure, RawPage, RawStaff, RawSystem,
    };
    use proptest::prelude::*;

    fn at(num: i64, den: i64) -> Fraction {
        Fraction { num, den }
    }

    fn read(kind: RawMarkingKind, before: usize) -> RawMarking {
        RawMarking {
            kind,
            before,
            before_upper: before,
            at: 0.0,
            past: 1.0,
            offset: None,
            below: true,
        }
    }

    /// 4/4 bars of four quarters, with `markings[i]` read in bar `i`.
    fn session(markings: Vec<Vec<RawMarking>>) -> Session {
        Session::from_pages(&pages(markings))
    }

    fn pages(markings: Vec<Vec<RawMarking>>) -> Vec<RawPage> {
        let measures = markings
            .into_iter()
            .enumerate()
            .map(|(i, markings)| RawMeasure {
                clef: (i == 0).then_some(RawClef::Treble),
                key: (i == 0).then_some(0),
                time: (i == 0).then_some((4, 4)),
                bounds: Some(Bounds {
                    x0: 100 * i as u32,
                    y0: 20,
                    x1: 100 * i as u32 + 99,
                    y1: 60,
                }),
                events: (0..4)
                    .map(|j| RawEvent {
                        marks: Vec::new(),
                        kind: RawEventKind::Notes(vec![RawHead::plain(j)]),
                        durations: vec![(Rational::QUARTER, 0.0)],
                        voice: None,
                        tuplet: None,
                        x: 100 * i as u32 + 10 + 20 * j as u32,
                    })
                    .collect(),
                markings,
                ..Default::default()
            })
            .collect();
        vec![RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
                parts: Vec::new(),
            }],
        }]
    }

    fn hairpin(from: Fraction, to_measure: usize, to: Fraction) -> Marking {
        Marking {
            offset: from,
            below: true,
            kind: MarkingKind::Hairpin {
                crescendo: true,
                to_measure,
                to,
            },
        }
    }

    fn dynamic(text: &str, offset: Fraction) -> Marking {
        Marking {
            offset,
            below: true,
            kind: MarkingKind::Dynamic { text: text.into() },
        }
    }

    /// Each measure's directions as (offset, what).
    fn written(session: &Session) -> Vec<Vec<(String, String)>> {
        let score = session.score();
        assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
        score.parts()[0]
            .measures()
            .iter()
            .map(|m| {
                m.directions()
                    .iter()
                    .map(|d| {
                        use transcribr_ir::DirectionKind as D;
                        let what = match &d.kind {
                            D::Dynamic(t) | D::Words(t) | D::Rehearsal(t) => t.clone(),
                            D::WedgeStart { crescendo: true } => "<".into(),
                            D::WedgeStart { crescendo: false } => ">".into(),
                            D::WedgeStop => "|".into(),
                            D::Tempo { per_minute, .. } => per_minute.to_string(),
                        };
                        let offset = d.offset.to_string();
                        let whole = offset.strip_suffix("/1").map(String::from);
                        (whole.unwrap_or(offset), what)
                    })
                    .collect()
            })
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_hairpin_is_one_marking_in_the_bar_it_starts_in() {
        let mut s = session(vec![
            vec![
                read(RawMarkingKind::Dynamic("p".into()), 0),
                read(RawMarkingKind::WedgeStart { crescendo: true }, 2),
            ],
            vec![],
            vec![read(RawMarkingKind::WedgeStop, 1)],
        ]);
        let first = s.markings(0, 0).unwrap();
        assert_eq!(
            first.markings,
            vec![dynamic("p", at(0, 1)), hairpin(at(1, 2), 2, at(1, 4))]
        );
        assert_eq!(first.places, vec![at(0, 1), at(1, 4), at(1, 2), at(3, 4)]);
        assert!(first.hairpins_from.is_empty());
        for later in [1, 2] {
            let m = s.markings(0, later).unwrap();
            assert!(m.markings.is_empty());
            assert_eq!(m.hairpins_from, vec![0]);
        }

        // Taking it away takes its end away too; the dynamic, unchanged,
        // stays as it was read.
        let before = written(&s);
        s.set_markings(0, 0, &first.markings).unwrap();
        assert_eq!(written(&s), before);
        assert!(!s.parts[0].measures[0].marked_by_hand);
        s.set_markings(0, 0, &first.markings[..1]).unwrap();
        assert_eq!(written(&s), vec![pairs(&[("0", "p")]), vec![], vec![]]);
        assert_eq!(s.parts[0].measures[0].markings[0].offset, None);
        assert!(s.parts[0].measures[2].marked_by_hand);
    }

    #[test]
    fn a_hairpin_read_ends_where_it_is_printed() {
        // Its ends after `before` notes, `past` the way to the next.
        let read_at = |start: (usize, f64), stop: (usize, f64)| {
            let end = |kind, (before, past)| RawMarking {
                past,
                ..read(kind, before)
            };
            let kind = RawMarkingKind::WedgeStart { crescendo: true };
            let bar = vec![end(kind, start), end(RawMarkingKind::WedgeStop, stop)];
            let mut s = session(vec![bar, vec![]]);
            // A half and two quarters.
            let voice = &mut s.parts[0].measures[0].readings[0].voices[0];
            voice.events.truncate(3);
            if let crate::ReadingEvent::Notes { duration, .. } = &mut voice.events[0] {
                *duration = at(1, 2);
            }
            written(&s).remove(0)
        };
        // Under the last note, to the end of the bar.
        assert_eq!(
            read_at((2, 0.9), (3, 0.95)),
            pairs(&[("3/4", "<"), ("1", "|")])
        );
        // From just after a note, to just before the next.
        assert_eq!(
            read_at((1, 0.1), (1, 0.9)),
            pairs(&[("0", "<"), ("1/2", "|")])
        );
        // Within a long note, to the nearest beat.
        assert_eq!(
            read_at((1, 0.45), (2, 0.1)),
            pairs(&[("1/4", "<"), ("1/2", "|")])
        );
        // So short that both ends are nearest the same place: it still
        // ends, and doesn't run on.
        assert_eq!(
            read_at((1, 0.0), (1, 0.1)),
            pairs(&[("0", "<"), ("1/2", "|")])
        );
    }

    #[test]
    fn hairpins_can_reach_a_bar_s_end_and_do_not_overlap() {
        let mut s = session(vec![vec![], vec![], vec![]]);
        s.set_markings(0, 0, &[hairpin(at(0, 1), 2, at(1, 1))])
            .unwrap();
        assert_eq!(
            written(&s),
            vec![pairs(&[("0", "<")]), vec![], pairs(&[("1", "|")])]
        );
        // One that starts inside it ends it there.
        s.set_markings(0, 1, &[hairpin(at(1, 2), 1, at(1, 1))])
            .unwrap();
        assert_eq!(
            written(&s),
            vec![
                pairs(&[("0", "<")]),
                pairs(&[("1/2", "|"), ("1/2", "<"), ("1", "|")]),
                vec![]
            ]
        );
        assert_eq!(
            s.markings(0, 0).unwrap().markings,
            vec![hairpin(at(0, 1), 1, at(1, 2))]
        );
    }

    #[test]
    fn a_bar_alone_shows_its_part_of_a_hairpin() {
        let mut s = session(vec![vec![], vec![], vec![]]);
        s.set_markings(0, 0, &[hairpin(at(1, 2), 2, at(1, 4))])
            .unwrap();
        let shown = |measure| {
            let mut alone = session(vec![vec![]]);
            alone.parts[0].measures[0].markings = s.markings_alone(0, measure);
            written(&alone).remove(0)
        };
        assert_eq!(shown(0), pairs(&[("1/2", "<"), ("1", "|")]));
        assert_eq!(shown(1), pairs(&[("0", "<"), ("1", "|")]));
        assert_eq!(shown(2), pairs(&[("0", "<"), ("1/4", "|")]));
    }

    #[test]
    fn markings_set_by_hand_outlast_a_new_reading_of_the_bars() {
        let raw = pages(vec![
            vec![read(RawMarkingKind::Dynamic("p".into()), 0)],
            vec![read(RawMarkingKind::Dynamic("f".into()), 0)],
        ]);
        let mut s = Session::from_pages(&raw);
        s.set_markings(0, 0, &[dynamic("mf", at(1, 4))]).unwrap();
        s.set_markings(0, 1, &[]).unwrap();
        // The bars' notes haven't been checked; that's something else.
        assert!(!s.parts[0].measures[0].reviewed);
        let mut again = Session::from_pages(&raw);
        again.keep_choices(&s);
        assert_eq!(written(&again), vec![pairs(&[("1/4", "mf")]), vec![]]);

        // Nor does it matter that their line has been made taller.
        let mut taller = raw.clone();
        for m in &mut taller[0].systems[0].staves[0].measures {
            m.bounds.as_mut().unwrap().y1 += 6;
        }
        let mut again = Session::from_pages(&taller);
        assert_ne!(
            again.parts[0].measures[0].location,
            s.parts[0].measures[0].location
        );
        again.keep_choices(&s);
        assert_eq!(written(&again), vec![pairs(&[("1/4", "mf")]), vec![]]);
    }

    #[test]
    fn chord_symbols_are_read_changed_and_kept() {
        let mut raw = pages(vec![vec![], vec![]]);
        let read = |text: &str, before| RawChord {
            text: text.into(),
            before,
            before_upper: before,
            ..Default::default()
        };
        // The last can't be made out.
        raw[0].systems[0].staves[0].measures[0].chords =
            vec![read("Cm7", 0), read("F7", 2), read("Qx", 3)];
        let mut s = Session::from_pages(&raw);
        let chord = |text: &str, offset| Marking {
            offset,
            below: false,
            kind: MarkingKind::Chord { text: text.into() },
        };
        let written = |s: &Session| -> Vec<(String, String)> {
            let score = s.score();
            assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
            score.parts()[0].measures()[0]
                .harmonies()
                .iter()
                .map(|h| (h.offset.to_string(), h.text.clone()))
                .collect()
        };
        let now = s.markings(0, 0).unwrap().markings;
        assert_eq!(now, vec![chord("Cm7", at(0, 1)), chord("F7", at(1, 2))]);

        // One changed, one moved, a dynamic added; what's left alone stays
        // as it was read.
        s.set_markings(
            0,
            0,
            &[
                chord("Cm7", at(0, 1)),
                chord("B♭7(♭9)/D", at(3, 4)),
                dynamic("p", at(0, 1)),
            ],
        )
        .unwrap();
        assert_eq!(written(&s), pairs(&[("0/1", "m7"), ("3/4", "7(♭9)")]));
        let chords = &s.parts[0].measures[0].chords;
        assert!(chords.contains(&read("Cm7", 0)) && chords.contains(&read("Qx", 3)));
        assert!(s.parts[0].measures[0].marked_by_hand);

        // Saved, and kept when the bars are read again.
        let saved = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&saved).unwrap(), s);
        let mut again = Session::from_pages(&raw);
        again.keep_choices(&s);
        assert_eq!(written(&again), written(&s));

        for bad in ["", "H7", "Cfoo"] {
            assert!(s.set_markings(0, 0, &[chord(bad, at(0, 1))]).is_err());
        }
        s.set_markings(0, 0, &[]).unwrap();
        assert!(written(&s).is_empty());
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let mut s = session(vec![vec![], vec![]]);
        let words = |text: &str| Marking {
            offset: at(0, 1),
            below: false,
            kind: MarkingKind::Words { text: text.into() },
        };
        let tempo = |beat_den, per_minute| Marking {
            offset: at(0, 1),
            below: false,
            kind: MarkingKind::Tempo {
                beat_den,
                dotted: false,
                per_minute,
            },
        };
        for bad in [
            dynamic("p", at(1, 1)),
            dynamic("p", at(-1, 4)),
            dynamic("p", at(1, 0)),
            dynamic(" ", at(0, 1)),
            words("a\u{1}b"),
            tempo(3, 120),
            tempo(4, 0),
            hairpin(at(1, 2), 0, at(1, 2)),
            hairpin(at(1, 2), 0, at(1, 4)),
            hairpin(at(1, 2), 1, at(5, 4)),
            hairpin(at(1, 2), 2, at(0, 1)),
        ] {
            let result = s.set_markings(0, 0, std::slice::from_ref(&bad));
            assert!(
                matches!(result, Err(ChoiceError::Unmarkable { .. })),
                "{bad:?}: {result:?}"
            );
        }
        assert!(s.set_markings(1, 0, &[]).is_err());
        assert!(s.set_markings(0, 2, &[]).is_err());
        assert_eq!(written(&s), vec![vec![], vec![]]);
        s.set_markings(0, 0, &[tempo(8, 200), words(" Swing ")])
            .unwrap();
        assert_eq!(written(&s)[0], pairs(&[("0", "200"), ("0", "Swing")]));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(100))]

        /// Whatever hairpins are put wherever, over whatever was read, the
        /// score verifies, and what's listed is what was asked for unless
        /// another hairpin cut it short.
        #[test]
        fn any_markings_verify(
            pages in prop::collection::vec(arb_page(), 1..3),
            edits in prop::collection::vec(
                (any::<prop::sample::Index>(), any::<prop::sample::Index>(), any::<prop::sample::Index>(), 0usize..4, any::<bool>()),
                0..12,
            ),
        ) {
            let mut s = Session::from_pages(&pages);
            for (measure, from, to, further, keep) in edits {
                let count = s.parts[0].measures.len();
                let measure = measure.index(count);
                let to_measure = (measure + further).min(count - 1);
                let here = s.markings(0, measure).unwrap();
                let mut ends = s.markings(0, to_measure).unwrap().places;
                ends.push(s.parts[0].measures[to_measure].length);
                let offset = here.places[from.index(here.places.len())];
                let new = hairpin(offset, to_measure, ends[to.index(ends.len())]);
                let mut markings = if keep { here.markings } else { Vec::new() };
                markings.push(new.clone());
                markings.push(dynamic("mf", offset));
                markings.push(Marking {
                    offset,
                    below: false,
                    kind: MarkingKind::Chord {
                        text: "G7/B".into(),
                    },
                });
                let alone = !keep;
                if s.set_markings(0, measure, &markings).is_err() {
                    continue;
                }
                let now = s.markings(0, measure).unwrap().markings;
                prop_assert!(now.contains(&dynamic("mf", offset)));
                if alone && to_measure == measure {
                    prop_assert!(now.contains(&new));
                }
                // Setting what's there changes nothing.
                let same = s.clone();
                s.set_markings(0, measure, &now).unwrap();
                prop_assert_eq!(&s, &same);
            }
            let score = s.score();
            prop_assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
            // Each bar by itself, one after another.
            let mut alone = s.clone();
            for (m, measure) in alone.parts[0].measures.iter_mut().enumerate() {
                measure.markings = s.markings_alone(0, m);
            }
            let score = alone.score();
            prop_assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
        }
    }
}
