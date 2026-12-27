use thiserror::Error;

use crate::attributes::{Clef, Key, Time};
use crate::direction::{Direction, DirectionKind};
use crate::event::{Event, NoteHead};
use crate::harmony::Harmony;
use crate::lyric::Lyric;
use crate::rational::Rational;
use crate::span::SpanId;
use crate::structure::Structure;

#[derive(Error, Debug)]
pub enum VoiceError {
    #[error("voice events sum to {actual}, but the measure length is {expected}")]
    WrongLength {
        expected: Rational,
        actual: Rational,
    },
    #[error("event has zero or negative duration")]
    NonPositiveDuration,
    #[error("beam run is not contiguous: events at positions {0:?} share a beam id with a gap between them")]
    DiscontiguousBeam(Vec<usize>),
    #[error("beam id is used by only one event; a beam needs at least two")]
    SingletonBeam,
    #[error("tuplet {0:?} is empty, out of range, overlaps another, or has a zero ratio")]
    BadTuplet(Tuplet),
}

/// A tuplet bracket over events `first..=last` of a voice: `actual`
/// notes in the time of `normal` (3 in 2 for a triplet). The events'
/// durations are their sounding lengths; each is written as the note
/// value `duration * actual / normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuplet {
    pub first: usize,
    pub last: usize,
    pub actual: u8,
    pub normal: u8,
}

impl Tuplet {
    /// The usual `normal` for a tuplet printed as just `actual`: duplets
    /// and other powers of two (they belong in compound time) in the
    /// time of three quarters as many (2:3, 4:3, 8:6), anything else in
    /// the time of the largest power of two below it (3:2, 5:4, 6:4,
    /// 7:4, 9:8, …).
    pub fn usual_normal(actual: u8) -> u8 {
        match actual {
            0..=1 => 1,
            2 => 3,
            n if n.is_power_of_two() => n / 4 * 3,
            n => 1 << (7 - (n - 1).leading_zeros()),
        }
    }
}

/// One voice within a measure. The only way to build one is
/// [`Voice::new`], which checks that the events sum to exactly the
/// measure's length and that every beam run is contiguous — so an
/// invalid voice cannot exist once constructed.
#[derive(Clone, Debug)]
pub struct Voice {
    events: Vec<Event>,
    tuplets: Vec<Tuplet>,
}

impl Voice {
    pub fn new(events: Vec<Event>, measure_length: Rational) -> Result<Self, VoiceError> {
        let mut total = Rational::ZERO;
        for event in &events {
            let duration = event.duration();
            if !duration.is_positive() {
                return Err(VoiceError::NonPositiveDuration);
            }
            total = total + duration;
        }
        if total != measure_length {
            return Err(VoiceError::WrongLength {
                expected: measure_length,
                actual: total,
            });
        }
        check_beam_contiguity(&events)?;
        Ok(Voice {
            events,
            tuplets: Vec::new(),
        })
    }

    /// [`Voice::new`] with tuplet brackets. Each must cover at least one
    /// event, lie within the voice, have a nonzero ratio, and not overlap
    /// another (they are kept in order).
    pub fn with_tuplets(
        events: Vec<Event>,
        measure_length: Rational,
        mut tuplets: Vec<Tuplet>,
    ) -> Result<Self, VoiceError> {
        let mut voice = Voice::new(events, measure_length)?;
        tuplets.sort_by_key(|t| t.first);
        let mut next_free = 0;
        for &t in &tuplets {
            if t.first < next_free
                || t.last < t.first
                || t.last >= voice.events.len()
                || t.actual == 0
                || t.normal == 0
            {
                return Err(VoiceError::BadTuplet(t));
            }
            next_free = t.last + 1;
        }
        voice.tuplets = tuplets;
        Ok(voice)
    }

    pub fn tuplets(&self) -> &[Tuplet] {
        &self.tuplets
    }

    /// The tuplet event `index` belongs to, if any.
    pub fn tuplet_of(&self, index: usize) -> Option<Tuplet> {
        self.tuplets
            .iter()
            .copied()
            .find(|t| (t.first..=t.last).contains(&index))
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The noteheads of event `index`, if it's a chord, to tie them.
    /// Ties and pitches don't bear on whether the voice adds up, so they
    /// can change after it's built (the part's tie registry keeps the
    /// ties paired).
    pub fn heads_mut(&mut self, index: usize) -> Option<&mut Vec<NoteHead>> {
        match self.events.get_mut(index)? {
            Event::Chord { notes, .. } => Some(notes),
            Event::Rest { .. } => None,
        }
    }

    /// The slurs that start and that stop at event `index`, if it's a
    /// chord, to add to them. Like ties, they don't bear on whether the
    /// voice adds up (the part's slur registry keeps them paired).
    pub fn slurs_mut(&mut self, index: usize) -> Option<(&mut Vec<SpanId>, &mut Vec<SpanId>)> {
        match self.events.get_mut(index)? {
            Event::Chord {
                slur_starts,
                slur_stops,
                ..
            } => Some((slur_starts, slur_stops)),
            Event::Rest { .. } => None,
        }
    }
}

fn check_beam_contiguity(events: &[Event]) -> Result<(), VoiceError> {
    use std::collections::HashMap;

    let mut runs: HashMap<crate::SpanId, Vec<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        if let Some(id) = event.beam_id() {
            runs.entry(id).or_default().push(index);
        }
    }
    for (_id, positions) in runs {
        if positions.len() < 2 {
            return Err(VoiceError::SingletonBeam);
        }
        let is_contiguous = positions
            .iter()
            .zip(positions.iter().skip(1))
            .all(|(a, b)| b - a == 1);
        if !is_contiguous {
            return Err(VoiceError::DiscontiguousBeam(positions));
        }
    }
    Ok(())
}

/// Attribute changes that take effect at the start of a measure. `None`
/// means "unchanged from the previous measure" (or treble/C major/4-4 if
/// this is the first measure and the field was never set).
#[derive(Clone, Debug, Default)]
pub struct MeasureAttributes {
    pub clef: Option<Clef>,
    pub key: Option<Key>,
    pub time: Option<Time>,
}

#[derive(Error, Debug)]
pub enum MeasureError {
    #[error("measure has no voices")]
    NoVoices,
    #[error(transparent)]
    Voice(#[from] VoiceError),
}

#[derive(Clone, Debug)]
pub struct Measure {
    attributes: MeasureAttributes,
    voices: Vec<Voice>,
    new_system: bool,
    multi_rest: Option<u32>,
    flagged: bool,
    harmonies: Vec<Harmony>,
    structure: Structure,
    directions: Vec<Direction>,
    lyrics: Vec<Lyric>,
}

impl Measure {
    /// Builds a measure from raw event lists, one per voice, validating
    /// each against `length`. This is the "sanitizer" entry point described
    /// in the plan is expected to call `Voice::new` per voice ahead of time
    /// and fall back to a measure rest on failure; `Measure::new` itself
    /// never silently fixes anything.
    pub fn new(attributes: MeasureAttributes, voices: Vec<Voice>) -> Result<Self, MeasureError> {
        if voices.is_empty() {
            return Err(MeasureError::NoVoices);
        }
        Ok(Measure {
            attributes,
            voices,
            new_system: false,
            multi_rest: None,
            flagged: false,
            harmonies: Vec::new(),
            structure: Structure::default(),
            directions: Vec::new(),
            lyrics: Vec::new(),
        })
    }

    /// A single-voice measure containing one measure rest — the
    /// irreducible, always-valid building block used by the skeleton
    /// fallback and by the sanitizer when nothing better can be built.
    pub fn rest(length: Rational, attributes: MeasureAttributes) -> Self {
        let voice = Voice::new(vec![Event::rest(length)], length)
            .expect("a single rest spanning the measure length is always valid");
        Measure {
            attributes,
            voices: vec![voice],
            new_system: false,
            multi_rest: None,
            flagged: false,
            harmonies: Vec::new(),
            structure: Structure::default(),
            directions: Vec::new(),
            lyrics: Vec::new(),
        }
    }

    /// The same measure with different attributes (clef, key, time).
    pub fn with_attributes(mut self, attributes: MeasureAttributes) -> Self {
        self.attributes = attributes;
        self
    }

    /// Marks this measure as the first of a new system (line of music).
    pub fn with_new_system(mut self) -> Self {
        self.new_system = true;
        self
    }

    /// Marks this measure as the start of a multi-bar rest spanning
    /// `count` measures (this one included). Whether the following
    /// `count - 1` measures exist and are all measure rests is checked
    /// by [`crate::PartBuilder::finish`], since it needs the whole part.
    pub fn with_multi_rest(mut self, count: u32) -> Self {
        self.multi_rest = Some(count);
        self
    }

    /// The measure with chord symbols, in order of their offsets. One
    /// whose offset isn't within the measure is dropped.
    pub fn with_harmonies(mut self, mut harmonies: Vec<Harmony>) -> Self {
        let length = self.length();
        harmonies.retain(|h| h.offset >= Rational::ZERO && h.offset < length);
        harmonies.sort_by_key(|h| h.offset);
        self.harmonies = harmonies;
        self
    }

    pub fn harmonies(&self) -> &[Harmony] {
        &self.harmonies
    }

    /// The measure with its repeats, ending, barline and jumps.
    pub fn with_structure(mut self, structure: Structure) -> Self {
        self.structure = structure;
        self
    }

    pub fn structure(&self) -> &Structure {
        &self.structure
    }

    /// The measure with its dynamics, hairpins, rehearsal marks, tempo
    /// marks and text, in order of their offsets (and at the same offset,
    /// in the order given: a hairpin's end must come before the next
    /// one's start). One whose offset isn't within the measure is dropped;
    /// a hairpin's end can be at the measure's end.
    pub fn with_directions(mut self, mut directions: Vec<Direction>) -> Self {
        let length = self.length();
        directions.retain(|d| {
            let ends = matches!(d.kind, DirectionKind::WedgeStop);
            d.offset >= Rational::ZERO && (d.offset < length || (ends && d.offset == length))
        });
        directions.sort_by_key(|d| d.offset);
        self.directions = directions;
        self
    }

    pub fn directions(&self) -> &[Direction] {
        &self.directions
    }

    /// The measure with what is sung in it, in order of place and verse.
    /// What isn't at the start of a note is dropped, and so is a second
    /// syllable of a verse on the same note.
    pub fn with_lyrics(mut self, mut lyrics: Vec<Lyric>) -> Self {
        lyrics.retain(|l| self.voice_singing(l.offset).is_some());
        lyrics.sort_by_key(|l| (l.offset, l.verse));
        lyrics.dedup_by_key(|l| (l.offset, l.verse));
        self.lyrics = lyrics;
        self
    }

    pub fn lyrics(&self) -> &[Lyric] {
        &self.lyrics
    }

    /// The voice (counting from 0) whose note at `offset` has the lyrics
    /// there: the first with one that starts there.
    pub fn voice_singing(&self, offset: Rational) -> Option<usize> {
        self.voices.iter().position(|voice| {
            let mut at = Rational::ZERO;
            voice.events().iter().any(|event| {
                let here = at == offset && matches!(event, Event::Chord { .. });
                at = at + event.duration();
                here
            })
        })
    }

    /// Marks this measure as uncertain, so the user can see where to
    /// look (written as a small "?" above the staff).
    pub fn with_flag(mut self) -> Self {
        self.flagged = true;
        self
    }

    pub fn new_system(&self) -> bool {
        self.new_system
    }

    pub fn multi_rest(&self) -> Option<u32> {
        self.multi_rest
    }

    pub fn flagged(&self) -> bool {
        self.flagged
    }

    /// `true` if every voice is a single rest filling the measure.
    pub fn is_measure_rest(&self) -> bool {
        self.voices
            .iter()
            .all(|v| v.events().len() == 1 && matches!(v.events()[0], Event::Rest { .. }))
    }

    pub fn attributes(&self) -> &MeasureAttributes {
        &self.attributes
    }

    pub fn voices(&self) -> &[Voice] {
        &self.voices
    }

    pub fn voice_mut(&mut self, index: usize) -> Option<&mut Voice> {
        self.voices.get_mut(index)
    }

    /// The measure's length (every voice sums to it, so the first voice's
    /// total).
    pub fn length(&self) -> Rational {
        self.voices
            .first()
            .map(|v| {
                v.events()
                    .iter()
                    .fold(Rational::ZERO, |acc, e| acc + e.duration())
            })
            .unwrap_or(Rational::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pitch;
    use crate::Step;

    #[test]
    fn full_measure_rest_is_valid() {
        let voice = Voice::new(vec![Event::rest(Rational::WHOLE)], Rational::WHOLE).unwrap();
        assert_eq!(voice.events().len(), 1);
    }

    #[test]
    fn short_voice_is_rejected() {
        let err = Voice::new(vec![Event::rest(Rational::QUARTER)], Rational::WHOLE).unwrap_err();
        assert!(matches!(err, VoiceError::WrongLength { .. }));
    }

    #[test]
    fn overfull_voice_is_rejected() {
        let events = vec![Event::rest(Rational::WHOLE), Event::rest(Rational::QUARTER)];
        let err = Voice::new(events, Rational::WHOLE).unwrap_err();
        assert!(matches!(err, VoiceError::WrongLength { .. }));
    }

    #[test]
    fn four_quarters_fill_four_four() {
        let pitch = Pitch::new(Step::C, 0, 4).unwrap();
        let events = vec![
            Event::note(pitch, Rational::QUARTER),
            Event::note(pitch, Rational::QUARTER),
            Event::note(pitch, Rational::QUARTER),
            Event::note(pitch, Rational::QUARTER),
        ];
        assert!(Voice::new(events, Rational::WHOLE).is_ok());
    }

    #[test]
    fn overlapping_tuplets_are_rejected() {
        let third = Rational::new(1, 12);
        let events = (0..12).map(|_| Event::rest(third)).collect::<Vec<_>>();
        let t = |first, last| Tuplet {
            first,
            last,
            actual: 3,
            normal: 2,
        };
        assert!(
            Voice::with_tuplets(events.clone(), Rational::WHOLE, vec![t(0, 2), t(3, 5)]).is_ok()
        );
        assert!(matches!(
            Voice::with_tuplets(events.clone(), Rational::WHOLE, vec![t(0, 3), t(3, 5)]),
            Err(VoiceError::BadTuplet(_))
        ));
        assert!(matches!(
            Voice::with_tuplets(events, Rational::WHOLE, vec![t(10, 12)]),
            Err(VoiceError::BadTuplet(_))
        ));
    }

    #[test]
    fn usual_tuplet_ratios() {
        let ratios: Vec<(u8, u8)> = (2..=9).map(|n| (n, Tuplet::usual_normal(n))).collect();
        assert_eq!(
            ratios,
            [
                (2, 3),
                (3, 2),
                (4, 3),
                (5, 4),
                (6, 4),
                (7, 4),
                (8, 6),
                (9, 8)
            ]
        );
    }

    #[test]
    fn measure_needs_at_least_one_voice() {
        let attrs = MeasureAttributes::default();
        assert!(matches!(
            Measure::new(attrs, vec![]),
            Err(MeasureError::NoVoices)
        ));
    }

    #[test]
    fn discontiguous_beam_is_rejected() {
        let pitch = Pitch::new(Step::C, 0, 4).unwrap();
        let mut registry = crate::SpanRegistry::new();
        let beam = registry.open();
        let beamed = |id| match Event::note(pitch, Rational::EIGHTH) {
            Event::Chord {
                notes,
                duration,
                slur_starts,
                slur_stops,
                tuplet_start,
                tuplet_stop,
                marks,
                ..
            } => Event::Chord {
                notes,
                duration,
                slur_starts,
                slur_stops,
                tuplet_start,
                tuplet_stop,
                beam_id: id,
                marks,
            },
            _ => unreachable!(),
        };
        let events = vec![
            beamed(Some(beam)),
            Event::rest(Rational::EIGHTH),
            beamed(Some(beam)),
            Event::rest(Rational::new(5, 8)),
        ];
        let err = Voice::new(events, Rational::WHOLE).unwrap_err();
        assert!(matches!(err, VoiceError::DiscontiguousBeam(_)));
    }
}
