//! The chord symbols, dynamics, hairpins, slurs, rehearsal and tempo marks,
//! text and lyrics of a review session, as a person sees and changes them: each at
//! a place in its bar, a hairpin or slur as one thing from where it starts
//! to where it ends (in that bar or a later one).
//!
//! The session keeps them as they were read ([`RawMarking`]), the two
//! ends of a hairpin or slur apart. A marking someone placed has its exact offset; one
//! that was read, and left alone, still follows the notes it was printed
//! at if another reading is chosen.

use serde::{Deserialize, Serialize};
use transcribr_ir::{AfterSyllable, Event, MeasureAttributes, Rational};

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
    /// Over the notes of `voice` (counting from 0), from the one at the
    /// marking's place to the one at `to` in measure `to_measure` of the
    /// part: this one or a later one.
    Slur {
        #[serde(default)]
        voice: usize,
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
    /// A syllable sung on the note at its place, in a verse (counting from
    /// 1).
    Lyric {
        verse: u8,
        text: String,
        #[serde(default)]
        then: AfterSyllable,
    },
}

/// More verses than are ever printed under a staff.
const MOST_VERSES: u8 = 20;

/// What there is to show and change in a bar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BarMarkings {
    /// In order of place. A hairpin or slur is listed in the bar it starts in.
    pub markings: Vec<Marking>,
    /// The measures where hairpins start that run into this one.
    pub hairpins_from: Vec<usize>,
    /// The same of slurs.
    pub slurs_from: Vec<usize>,
    /// Where each voice's notes start, rests left out: what a slur can go
    /// from and to.
    pub notes: Vec<Vec<Fraction>>,
    /// Places to put something: the beats, and where notes start.
    pub places: Vec<Fraction>,
    /// The note value of a beat (4: quarters).
    pub beat_den: u32,
}

/// One end of a hairpin or slur: a place in a measure, and which of the measure's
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

/// What goes from one place to another.
#[derive(Clone, Copy, Debug)]
enum LineKind {
    Hairpin { crescendo: bool },
    Slur { voice: usize },
}

impl LineKind {
    /// Lines on the same track can't be open at the same time: hairpins, or
    /// the slurs of one voice.
    fn track(&self) -> Option<usize> {
        match *self {
            LineKind::Hairpin { .. } => None,
            LineKind::Slur { voice } => Some(voice),
        }
    }

    fn start(&self) -> RawMarkingKind {
        match *self {
            LineKind::Hairpin { crescendo } => RawMarkingKind::WedgeStart { crescendo },
            LineKind::Slur { voice } => RawMarkingKind::SlurStart { voice },
        }
    }

    fn stop(&self) -> RawMarkingKind {
        match *self {
            LineKind::Hairpin { .. } => RawMarkingKind::WedgeStop,
            LineKind::Slur { voice } => RawMarkingKind::SlurStop { voice },
        }
    }
}

/// A hairpin or slur.
#[derive(Clone, Copy, Debug)]
struct Line {
    kind: LineKind,
    below: bool,
    start: End,
    stop: End,
}

/// A slur over the notes of a voice, from one measure and offset in it to
/// another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slur {
    pub voice: usize,
    pub from: (usize, Rational),
    pub to: (usize, Rational),
}

/// Where a listed marking comes from.
enum Source {
    Raw(usize),
    Line(Line),
    Chord(usize),
}

pub(crate) fn is_wedge(marking: &RawMarking) -> bool {
    matches!(
        marking.kind,
        RawMarkingKind::WedgeStart { .. } | RawMarkingKind::WedgeStop
    )
}

/// Whether it is one end of a hairpin or slur.
fn is_end(marking: &RawMarking) -> bool {
    is_wedge(marking)
        || matches!(
            marking.kind,
            RawMarkingKind::SlurStart { .. } | RawMarkingKind::SlurStop { .. }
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
        lower: false,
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

    /// The part's hairpins and slurs. Hairpins are paired as
    /// [`Session::score`] pairs them: one that starts inside another ends
    /// that one. What isn't paired isn't there, and a slur always has its
    /// own stop, so one still open where the next starts has lost it.
    fn lines(&self) -> Vec<Line> {
        let mut out = Vec::new();
        let mut open: Vec<Line> = Vec::new();
        for (measure, m) in self.measures.iter().enumerate() {
            if !m.markings.iter().any(is_end) {
                continue;
            }
            for (offset, raw, marking) in self.place(measure).in_order(&m.markings) {
                let here = End {
                    measure,
                    offset,
                    raw: Some(raw),
                };
                let (track, starts) = match marking.kind {
                    RawMarkingKind::WedgeStart { crescendo } => {
                        (None, Some(LineKind::Hairpin { crescendo }))
                    }
                    RawMarkingKind::WedgeStop => (None, None),
                    RawMarkingKind::SlurStart { voice } => {
                        (Some(voice), Some(LineKind::Slur { voice }))
                    }
                    RawMarkingKind::SlurStop { voice } => (Some(voice), None),
                    _ => continue,
                };
                let before = open
                    .iter()
                    .position(|l| l.kind.track() == track)
                    .map(|i| open.remove(i));
                match (before, starts) {
                    (Some(line), None) => out.push(Line { stop: here, ..line }),
                    (Some(line), Some(_)) if track.is_none() => out.push(Line {
                        stop: End { raw: None, ..here },
                        ..line
                    }),
                    _ => {}
                }
                open.extend(starts.map(|kind| Line {
                    kind,
                    below: marking.below,
                    start: here,
                    stop: here,
                }));
            }
        }
        out.retain(|l| l.start.at() < l.stop.at());
        out.sort_by_key(|l| l.start.at());
        out
    }

    /// Its slurs.
    pub(crate) fn slurs(&self) -> Vec<Slur> {
        self.lines()
            .into_iter()
            .filter_map(|l| match l.kind {
                LineKind::Slur { voice } => Some(Slur {
                    voice,
                    from: l.start.at(),
                    to: l.stop.at(),
                }),
                LineKind::Hairpin { .. } => None,
            })
            .collect()
    }

    /// The markings of a measure, each with where it comes from.
    fn listed(&self, measure: usize, lines: &[Line]) -> Vec<(Marking, Source)> {
        let raw = &self.measures[measure].markings;
        let mut out: Vec<(Rational, Marking, Source)> = Vec::new();
        for (offset, index, marking) in self.place(measure).in_order(raw) {
            let kind = match &marking.kind {
                RawMarkingKind::Dynamic(text) => MarkingKind::Dynamic { text: text.clone() },
                RawMarkingKind::Rehearsal(text) => MarkingKind::Rehearsal { text: text.clone() },
                RawMarkingKind::Words(text) => MarkingKind::Words { text: text.clone() },
                RawMarkingKind::Lyric { verse, text, then } => MarkingKind::Lyric {
                    verse: *verse,
                    text: text.clone(),
                    then: *then,
                },
                &RawMarkingKind::Tempo {
                    beat_den,
                    dotted,
                    per_minute,
                } => MarkingKind::Tempo {
                    beat_den,
                    dotted,
                    per_minute,
                },
                RawMarkingKind::WedgeStart { .. }
                | RawMarkingKind::WedgeStop
                | RawMarkingKind::SlurStart { .. }
                | RawMarkingKind::SlurStop { .. } => continue,
            };
            let marking = Marking {
                offset: Fraction::of(offset),
                below: marking.below,
                kind,
            };
            out.push((offset, marking, Source::Raw(index)));
        }
        for l in lines.iter().filter(|l| l.start.measure == measure) {
            let (to_measure, to) = (l.stop.measure, Fraction::of(l.stop.offset));
            let marking = Marking {
                offset: Fraction::of(l.start.offset),
                below: l.below,
                kind: match l.kind {
                    LineKind::Hairpin { crescendo } => MarkingKind::Hairpin {
                        crescendo,
                        to_measure,
                        to,
                    },
                    LineKind::Slur { voice } => MarkingKind::Slur {
                        voice,
                        to_measure,
                        to,
                    },
                },
            };
            out.push((l.start.offset, marking, Source::Line(*l)));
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
            MarkingKind::Lyric { verse, text: t, .. } => {
                text(t)?;
                (1..=MOST_VERSES)
                    .contains(verse)
                    .then_some(())
                    .ok_or("there is no such verse")
            }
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
            &MarkingKind::Hairpin { to_measure, to, .. }
            | &MarkingKind::Slur { to_measure, to, .. } => {
                if to_measure >= self.measures.len() {
                    return Err("it ends in a bar that isn't there");
                }
                let stop = within(to)
                    .filter(|&o| o <= self.length(to_measure))
                    .ok_or("its end isn't in the bar")?;
                if (to_measure, stop) <= (measure, start) {
                    return Err("it ends before it starts");
                }
                if matches!(marking.kind, MarkingKind::Slur { voice, .. } if voice >= 4) {
                    return Err("there is no such voice");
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

    /// The chord symbols, dynamics, hairpins, slurs, rehearsal and tempo
    /// marks, text and lyrics of a measure.
    pub fn markings(&self, part: usize, measure: usize) -> Result<BarMarkings, ChoiceError> {
        let p = self.part_with(part, measure)?;
        let lines = p.lines();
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
        let (music, _) = notes(p.reading(measure), length, MeasureAttributes::default());
        let mut notes = Vec::new();
        for voice in music.voices() {
            let mut at = Rational::ZERO;
            let mut starts = Vec::new();
            for event in voice.events() {
                places.push(at);
                if matches!(event, Event::Chord { .. }) {
                    starts.push(Fraction::of(at));
                }
                at = at + event.duration();
            }
            notes.push(starts);
        }
        let from = |slurs: bool| {
            lines
                .iter()
                .filter(|l| l.kind.track().is_some() == slurs && l.start.measure < measure)
                // A hairpin that ends as the bar starts isn't in it; a slur
                // is, on its first note.
                .filter(|l| match slurs {
                    true => l.stop.measure >= measure,
                    false => l.stop.at() > (measure, Rational::ZERO),
                })
                .map(|l| l.start.measure)
                .collect()
        };
        places.sort();
        places.dedup();
        Ok(BarMarkings {
            markings: p
                .listed(measure, &lines)
                .into_iter()
                .map(|(m, _)| m)
                .collect(),
            hairpins_from: from(false),
            slurs_from: from(true),
            notes,
            places: places.into_iter().map(Fraction::of).collect(),
            beat_den,
        })
    }

    /// Replaces a measure's markings with `markings`. Hairpins and slurs
    /// that start in other measures stay, but only one hairpin, and one slur
    /// of a voice, can be open at a time: where two would overlap, the
    /// earlier one ends where the later one starts.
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
        let mut lines = p.lines();
        // What hasn't changed stays as it was read.
        let mut before = p.listed(measure, &lines);
        if before.iter().map(|(m, _)| m).eq(markings) {
            return Ok(());
        }
        lines.retain(|l| l.start.measure != measure);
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
                (_, Some(Source::Line(l))) => {
                    lines.push(l);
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
                    &MarkingKind::Hairpin { to_measure, to, .. }
                    | &MarkingKind::Slur { to_measure, to, .. },
                    None,
                ) => {
                    let end = |measure, offset| End {
                        measure,
                        offset,
                        raw: None,
                    };
                    lines.push(Line {
                        kind: match marking.kind {
                            MarkingKind::Hairpin { crescendo, .. } => {
                                LineKind::Hairpin { crescendo }
                            }
                            MarkingKind::Slur { voice, .. } => LineKind::Slur { voice },
                            _ => continue,
                        },
                        below: marking.below,
                        start: end(measure, offset),
                        stop: end(to_measure, to.to_offset().unwrap_or(Rational::ZERO)),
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
                (MarkingKind::Lyric { verse, text, then }, None) => RawMarkingKind::Lyric {
                    verse: *verse,
                    text: text.trim().to_string(),
                    then: *then,
                },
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

        lines.sort_by_key(|l| l.start.at());
        for i in 0..lines.len() {
            let track = lines[i].kind.track();
            let Some(next) = lines[i + 1..].iter().find(|l| l.kind.track() == track) else {
                continue;
            };
            let next = next.start;
            if lines[i].stop.at() > next.at() {
                lines[i].stop = End { raw: None, ..next };
            }
        }
        lines.retain(|l| l.start.at() < l.stop.at());

        for (at, m) in self.parts[part].measures.iter_mut().enumerate() {
            let mut now: Vec<RawMarking> = m
                .markings
                .iter()
                .enumerate()
                .filter(|(i, raw)| {
                    if is_end(raw) {
                        lines
                            .iter()
                            .any(|l| l.start.is(at, *i) || l.stop.is(at, *i))
                    } else {
                        at != measure
                    }
                })
                .map(|(_, raw)| raw.clone())
                .collect();
            for l in &lines {
                if l.start.measure == at && l.start.raw.is_none() {
                    now.push(placed(l.kind.start(), l.start.offset, l.below));
                }
                if l.stop.measure == at && l.stop.raw.is_none() {
                    now.push(placed(l.kind.stop(), l.stop.offset, l.below));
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
    /// before it starts with it, and one that goes on ends with it. Slurs
    /// are left out ([`Session::slurs_around`]).
    pub fn markings_alone(&self, part: usize, measure: usize) -> Vec<RawMarking> {
        let Ok(p) = self.part_with(part, measure) else {
            return Vec::new();
        };
        let raw = &p.measures[measure].markings;
        let mut out: Vec<RawMarking> = raw.iter().filter(|m| !is_end(m)).cloned().collect();
        for l in p.lines() {
            if matches!(l.kind, LineKind::Slur { .. })
                || l.start.measure > measure
                || l.stop.at() <= (measure, Rational::ZERO)
            {
                continue;
            }
            let end = |end: End, kind: RawMarkingKind, cut: Rational| {
                if end.measure != measure {
                    placed(kind, cut, l.below)
                } else if let Some(i) = end.raw {
                    raw[i].clone()
                } else {
                    placed(kind, end.offset, l.below)
                }
            };
            out.push(end(l.start, l.kind.start(), Rational::ZERO));
            out.push(end(l.stop, l.kind.stop(), p.length(measure)));
        }
        out
    }

    /// Whether a hairpin goes on into `measure` from the one before, and
    /// whether one goes on from it into the next: where they are cut in
    /// [`Session::markings_alone`].
    pub fn hairpins_across(&self, part: usize, measure: usize) -> (bool, bool) {
        let lines = self.parts.get(part).map(SessionPart::lines);
        let lines = lines.unwrap_or_default();
        let over = |next: usize| {
            lines.iter().any(|l| {
                matches!(l.kind, LineKind::Hairpin { .. })
                    && l.start.measure < next
                    && l.stop.at() > (next, Rational::ZERO)
            })
        };
        (over(measure), over(measure + 1))
    }

    /// The voices with a slur into `measure` from an earlier one, and those
    /// with one on to a later one.
    pub fn slurs_across(&self, part: usize, measure: usize) -> (Vec<usize>, Vec<usize>) {
        let slurs = self.parts.get(part).map(SessionPart::slurs);
        let slurs = slurs.unwrap_or_default();
        let into = slurs
            .iter()
            .filter(|s| s.from.0 < measure && s.to.0 >= measure);
        let on = slurs
            .iter()
            .filter(|s| s.from.0 <= measure && s.to.0 > measure);
        (
            into.map(|s| s.voice).collect(),
            on.map(|s| s.voice).collect(),
        )
    }

    /// The ends of the slurs at `measure`, for showing it with the measures
    /// from `first` on before it: each with the one of those it goes in,
    /// counting from 0. One from further back starts with the first. One
    /// that goes on ends with the measure, or if `onward`, at the start of
    /// another shown after it.
    pub fn slurs_around(
        &self,
        part: usize,
        first: usize,
        measure: usize,
        onward: bool,
    ) -> Vec<(usize, RawMarking)> {
        let Ok(p) = self.part_with(part, measure) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for Slur { voice, from, to } in p.slurs() {
            if from.0 > measure || to.0 < measure {
                continue;
            }
            let from = from.max((first, Rational::ZERO));
            let to = match (to.0 > measure, onward) {
                (false, _) => to,
                (true, true) => (measure + 1, Rational::ZERO),
                (true, false) => (measure, p.length(measure)),
            };
            let kind = LineKind::Slur { voice };
            out.push((from.0 - first, placed(kind.start(), from.1, false)));
            out.push((to.0 - first, placed(kind.stop(), to.1, false)));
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
            lower: false,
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

    fn slur(voice: usize, from: Fraction, to_measure: usize, to: Fraction) -> Marking {
        Marking {
            offset: from,
            below: false,
            kind: MarkingKind::Slur {
                voice,
                to_measure,
                to,
            },
        }
    }

    /// The slurs in the score, each as the (measure, event) of its ends.
    fn slurred(session: &Session) -> Vec<((usize, usize), (usize, usize))> {
        let score = session.score();
        assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
        let mut starts = Vec::new();
        let mut stops = std::collections::BTreeMap::new();
        for (m, measure) in score.parts()[0].measures().iter().enumerate() {
            for voice in measure.voices() {
                for (e, event) in voice.events().iter().enumerate() {
                    if let Event::Chord {
                        slur_starts,
                        slur_stops,
                        ..
                    } = event
                    {
                        starts.extend(slur_starts.iter().map(|&id| (id, (m, e))));
                        stops.extend(slur_stops.iter().map(|&id| (id, (m, e))));
                    }
                }
            }
        }
        starts.iter().map(|(id, at)| (*at, stops[id])).collect()
    }

    #[test]
    fn slurs_go_over_bars_and_are_taken_away_whole() {
        let mut s = session(vec![vec![], vec![], vec![]]);
        // Two in a row, the second from the note the first ends at, and a
        // hairpin at the same time.
        let first = slur(0, at(1, 2), 1, at(1, 4));
        s.set_markings(0, 0, &[first.clone(), hairpin(at(0, 1), 2, at(1, 1))])
            .unwrap();
        s.set_markings(0, 1, &[slur(0, at(1, 4), 2, at(0, 1))])
            .unwrap();
        assert_eq!(slurred(&s), [((0, 2), (1, 1)), ((1, 1), (2, 0))]);
        let last = s.markings(0, 2).unwrap();
        assert_eq!((last.slurs_from, last.hairpins_from), (vec![1], vec![0]));
        assert_eq!(last.notes, [[at(0, 1), at(1, 4), at(1, 2), at(3, 4)]]);

        // Saved, and kept when the bars are read again.
        let saved = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&saved).unwrap(), s);
        let mut again = Session::from_pages(&pages(vec![vec![], vec![], vec![]]));
        again.keep_choices(&s);
        assert_eq!(slurred(&again), slurred(&s));

        // One that starts inside another ends it there.
        s.set_markings(0, 1, &[slur(0, at(0, 1), 1, at(3, 4))])
            .unwrap();
        assert_eq!(slurred(&s), [((0, 2), (1, 0)), ((1, 0), (1, 3))]);

        s.set_markings(0, 1, &[]).unwrap();
        s.set_markings(0, 0, &[]).unwrap();
        assert!(slurred(&s).is_empty());
        assert!(s.parts[0].measures.iter().all(|m| m.markings.is_empty()));

        for bad in [
            slur(0, at(1, 2), 0, at(1, 2)),
            slur(0, at(1, 2), 3, at(0, 1)),
            slur(9, at(0, 1), 1, at(0, 1)),
        ] {
            assert!(s.set_markings(0, 0, &[bad]).is_err());
        }
    }

    #[test]
    fn a_slur_keeps_to_the_notes_there_are() {
        let mut s = session(vec![vec![], vec![], vec![]]);
        s.set_markings(0, 0, &[slur(0, at(3, 4), 2, at(0, 1))])
            .unwrap();
        // The last bar now starts with a rest: it ends on the note before.
        let events = &mut s.parts[0].measures[2].readings[0].voices[0].events;
        events[0] = crate::ReadingEvent::Rest {
            duration: at(1, 4),
            marks: Vec::new(),
        };
        assert_eq!(slurred(&s), [((0, 3), (1, 3))]);
        // Nothing left to go to: no slur, and the rest is as it was.
        for m in [1, 2] {
            s.parts[0].measures[m].readings[0].voices.clear();
        }
        assert!(slurred(&s).is_empty());
    }

    #[test]
    fn a_slur_that_lost_its_end_does_not_run_on() {
        let mut s = session(vec![vec![], vec![], vec![]]);
        s.set_markings(0, 0, &[slur(0, at(0, 1), 1, at(0, 1))])
            .unwrap();
        s.set_markings(0, 2, &[slur(0, at(0, 1), 2, at(1, 2))])
            .unwrap();
        s.parts[0].measures[1].markings.clear();
        assert_eq!(slurred(&s), [((2, 0), (2, 2))]);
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
        let across: Vec<_> = (0..3).map(|m| s.hairpins_across(0, m)).collect();
        assert_eq!(across, [(false, true), (true, true), (true, false)]);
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

    /// Each measure's lyrics as (offset, verse, text and what follows).
    fn sung(session: &Session) -> Vec<Vec<(String, u8, String)>> {
        let score = session.score();
        assert!(!transcribr_musicxml::write_verified(&score).fell_back_to_skeleton);
        let sung = |l: &transcribr_ir::Lyric| {
            let then = match l.then {
                AfterSyllable::Space => "",
                AfterSyllable::Hyphen => "-",
                AfterSyllable::Extender => "_",
            };
            (l.offset.to_string(), l.verse, format!("{}{then}", l.text))
        };
        let measures = score.parts()[0].measures().iter();
        measures
            .map(|m| m.lyrics().iter().map(sung).collect())
            .collect()
    }

    #[test]
    fn lyrics_are_read_changed_and_follow_their_notes() {
        let syllable = |verse, text: &str, then| RawMarkingKind::Lyric {
            verse,
            text: text.into(),
            then,
        };
        let mut s = session(vec![
            vec![
                read(syllable(1, "Glo", AfterSyllable::Hyphen), 1),
                read(syllable(1, "ria", AfterSyllable::Extender), 2),
                read(syllable(2, "Sing", AfterSyllable::Space), 1),
            ],
            vec![],
        ]);
        let says = |offset: &str, verse, text: &str| (offset.to_string(), verse, text.to_string());
        assert_eq!(
            sung(&s)[0],
            [
                says("1/4", 1, "Glo-"),
                says("1/4", 2, "Sing"),
                says("1/2", 1, "ria_")
            ]
        );
        let mut markings = s.markings(0, 0).unwrap().markings;
        assert_eq!(markings.len(), 3);
        let MarkingKind::Lyric { text, .. } = &mut markings[2].kind else {
            panic!("{markings:?}");
        };
        *text = " ry ".into();
        markings.push(Marking {
            offset: at(3, 4),
            below: true,
            kind: MarkingKind::Lyric {
                verse: 1,
                text: "be".into(),
                then: AfterSyllable::Space,
            },
        });
        s.set_markings(0, 0, &markings).unwrap();
        assert_eq!(
            sung(&s)[0][2..],
            [says("1/2", 1, "ry_"), says("3/4", 1, "be")]
        );
        // The third quarter becomes a rest: what was sung on it goes to the
        // next note.
        let mut reading = s.parts[0].measures[0].readings[0].clone();
        reading.voices[0].events[1] = crate::ReadingEvent::Rest {
            duration: at(1, 4),
            marks: Vec::new(),
        };
        s.edit(0, 0, reading).unwrap();
        assert_eq!(sung(&s)[0][0], says("1/2", 1, "Glo-"));
        let no_verse = Marking {
            offset: at(0, 1),
            below: true,
            kind: MarkingKind::Lyric {
                verse: 0,
                text: "la".into(),
                then: AfterSyllable::Space,
            },
        };
        assert!(s.set_markings(0, 1, &[no_verse]).is_err());
    }

    #[test]
    fn lyrics_of_voice_2_are_sung_on_its_notes() {
        let lyric = RawMarkingKind::Lyric {
            verse: 1,
            text: "dom".into(),
            then: AfterSyllable::Space,
        };
        // After a note of voice 1 and one of voice 2: on voice 2's second.
        let dom = RawMarking {
            before_upper: 1,
            lower: true,
            ..read(lyric, 2)
        };
        let mut pages = pages(vec![vec![dom], vec![]]);
        let events = &mut pages[0].systems[0].staves[0].measures[0].events;
        let note = |x: u32, voice: u8| {
            let (num, den) = if voice == 1 { (1, 2) } else { (1, 4) };
            RawEvent {
                durations: vec![(Rational::new(num, den), 0.0)],
                voice: Some(voice),
                x,
                ..events[0].clone()
            }
        };
        let both = [(10, 1), (10, 2), (30, 2), (50, 1), (50, 2), (70, 2)];
        *events = both.map(|(x, voice)| note(x, voice)).to_vec();
        let s = Session::from_pages(&pages);
        assert_eq!(sung(&s)[0], [("1/4".to_string(), 1, "dom".to_string())]);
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
                let over = slur(to_measure % 2, offset, to_measure, ends[to.index(ends.len())]);
                markings.push(over.clone());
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
                    prop_assert!(now.contains(&over));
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
