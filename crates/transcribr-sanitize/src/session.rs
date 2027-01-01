//! A review session: everything [`crate::sanitize`] decides, kept open so
//! that a person can look at the uncertain measures and pick another
//! reading before the score is written. Building one from recognized
//! pages and taking every default choice gives exactly what `sanitize`
//! gives; it is in fact how `sanitize` works.
//!
//! The session is plain data (serde), so a GUI or the CLI can save and
//! load it. Nothing loaded is trusted: [`Session::score`] rebuilds the
//! score through the IR's checks, and a reading that doesn't pass them
//! becomes a measure rest.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use transcribr_ir::{
    skeleton, Clef, ClefSign, Direction, DirectionKind, Event, Harmony, Heading, Key, Lyric, Mark,
    Measure, MeasureAttributes, NoteHead, PartBuilder, Pitch, Rational, Score, Step, Time, Tuplet,
    Voice,
};

use crate::markings::Slur;
use crate::music::{self, MeasureVoices, Ties};
use crate::structure::Player;
use crate::{
    consensus_time, four_four, link_slur, link_ties, time_by_rhythm, RawClef, RawMeasure, RawPage,
    RawSystem,
};

/// How many readings of a measure are kept, the default included.
pub const READINGS: usize = 3;

/// Recognized music with the choices still open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub parts: Vec<SessionPart>,
    /// What a single-part session is played on, by name ("Tenor
    /// Saxophone"): it names the part and says how it transposes. `None`
    /// leaves the part unnamed, at concert pitch.
    #[serde(default)]
    pub instrument: Option<String>,
    /// The titles, credits and part name on its first page of music.
    #[serde(default, skip_serializing_if = "Heading::is_empty")]
    pub heading: Heading,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionPart {
    pub name: String,
    /// What it's called in the score, as printed beside its staff or as a
    /// person called it. `None`: after what it's played on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What it's played on, in a session of several parts (else that is
    /// [`Session::instrument`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<String>,
    /// How far from what is written it sounds, by name, where that isn't as
    /// its instrument usually does (a horn in a score at concert pitch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transposition: Option<String>,
    /// A further staff of the instrument of the part before it, such as a
    /// piano's left hand.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    /// The measures as seen on the page: a multi-bar rest is one of them.
    pub measures: Vec<SessionMeasure>,
}

/// One measure as seen on the page, with its possible readings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeasure {
    /// Where it is on the page; `None` for a measure the recognizer
    /// didn't find on this staff (added so the parts line up).
    pub location: Option<Location>,
    /// Clef, key and time changes at its start (all three set on a part's
    /// first measure).
    pub attributes: Attributes,
    /// Its length, from the time signature in force.
    pub length: Fraction,
    /// The first measure of a system (line of music).
    pub new_system: bool,
    /// How many measures of the score this stands for: more than one
    /// after a multi-bar rest, here or on another staff of the system.
    pub count: u32,
    /// The extra measures are a multi-bar rest every staff shares
    /// (otherwise they are plain measure rests, flagged).
    pub multi_rest: bool,
    /// Why recognition is unsure of this measure, whatever the reading.
    pub flags: Vec<Flag>,
    /// The readings, most likely first, then an empty bar (a measure
    /// rest) if none of them is, then one written by hand if someone
    /// wrote one; never empty.
    pub readings: Vec<Reading>,
    /// The reading taken: 0 unless someone chose another.
    pub chosen: usize,
    /// Someone has chosen a reading here: it is no longer flagged.
    pub reviewed: bool,
    /// Chord symbols printed over the measure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<crate::RawChord>,
    /// Repeats, ending, barline and jumps.
    #[serde(default)]
    pub structure: crate::RawStructure,
    /// Dynamics, hairpins, rehearsal and tempo marks, text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markings: Vec<crate::RawMarking>,
    /// Someone has changed the markings or chord symbols
    /// ([`Session::set_markings`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_by_hand: bool,
    /// Plays the same as this measure of its part (by index): it takes
    /// that measure's reading, whatever is chosen there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<usize>,
    /// `same_as` was set by [`Session::link_lookalikes`], not by a person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_linked: bool,
    /// Someone unlinked it: it is never linked automatically again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_apart: bool,
}

/// A page (in the order given, counting from 0) and a box on it, in
/// pixels of that page as recognized (after deskewing): the measure's
/// columns across its staff's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub page: usize,
    pub bounds: Bounds,
}

impl Location {
    /// The same place on the page, though its line may have been made
    /// taller or shorter: the same columns, each box's middle within the
    /// other's height.
    fn same_place(&self, other: &Location) -> bool {
        let (a, b) = (self.bounds, other.bounds);
        let middle_in = |a: Bounds, b: Bounds| (2 * b.y0..=2 * b.y1).contains(&(a.y0 + a.y1));
        self.page == other.page
            && (a.x0, a.x1) == (b.x0, b.x1)
            && middle_in(a, b)
            && middle_in(b, a)
    }
}

/// A box in pixels, edges included.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bounds {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

/// Why a measure is worth a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    /// The staff had no measure here (it is a measure rest).
    MissingMeasure,
    /// Its barlines weren't found on every staff, or it has no closing
    /// barline.
    UncertainBarline,
    /// A multi-bar rest whose count couldn't be read confidently, is
    /// less than two, or isn't shared by the other staves.
    MultiRestCount,
    /// The staves read different time signatures here, or one that can't
    /// be written; or none was read, and the time was told by the rhythm.
    DisputedTime,
    /// No clef was read at the start of the system.
    UnreadClef,
    /// The reading has tuplets inferred from the rhythm: no number is
    /// printed at them.
    InferredTuplet,
    /// A voice of the reading was only partly written and has been
    /// filled out with rests.
    PaddedVoice,
    /// Nothing read fills the measure, so it is a measure rest.
    RestFallback,
    /// Nothing read added up, so the notes are kept with durations
    /// guessed to fit.
    GuessedRhythm,
    /// Nothing was recognized at all: on the whole sheet, or in a line
    /// recognition missed, drawn in by hand.
    NothingRecognized,
}

/// One way to read a measure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// The solver's cost (lower is likelier); 0 for a measure rest.
    pub cost: f64,
    /// Its voices; none for a measure rest.
    pub voices: Vec<ReadingVoice>,
    /// Why this reading is uncertain.
    pub flags: Vec<Flag>,
    /// Written by hand ([`Session::edit`]) rather than recognized.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    /// Which of its events weren't read, but put in as the rhythm lacks
    /// them, in order. What is printed at an event doesn't count them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadingVoice {
    pub events: Vec<ReadingEvent>,
    pub tuplets: Vec<TupletSpan>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReadingEvent {
    Rest {
        duration: Fraction,
        /// A fermata, a breath or a caesura at it.
        #[serde(
            with = "crate::music::marks",
            default,
            skip_serializing_if = "Vec::is_empty"
        )]
        marks: Vec<Mark>,
    },
    Notes {
        duration: Fraction,
        pitches: Vec<SessionPitch>,
        /// Pitches tied on to the next note.
        tied: Vec<SessionPitch>,
        /// Drawn as slashes (rhythm only).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        slash: bool,
        /// Drawn as x noteheads.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cross: bool,
        /// Articulations, ornaments, slides and the like.
        #[serde(
            with = "crate::music::marks",
            default,
            skip_serializing_if = "Vec::is_empty"
        )]
        marks: Vec<Mark>,
    },
}

/// Events `first..=last` of a voice in the ratio `actual:normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TupletSpan {
    pub first: usize,
    pub last: usize,
    pub actual: u8,
    pub normal: u8,
}

/// A fraction of a whole note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fraction {
    pub num: i64,
    pub den: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPitch {
    pub step: StepName,
    pub alter: i8,
    pub octave: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepName {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attributes {
    pub clef: Option<SessionClef>,
    /// Sharps (positive) or flats (negative).
    pub key: Option<i8>,
    /// Beats and beat type.
    pub time: Option<(u8, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClef {
    pub sign: SignName,
    pub line: u8,
    pub octave_change: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignName {
    G,
    F,
    C,
    Percussion,
}

/// A choice of reading for one measure, as a GUI or a choices file
/// gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub part: usize,
    pub measure: usize,
    pub reading: usize,
}

/// Why a reading written by hand doesn't fit its measure. Voices and
/// events count from 0.
#[derive(Error, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReadingError {
    #[error("voice {voice} is {}/{} of a whole note short", .by.num, .by.den)]
    Short { voice: usize, by: Fraction },
    #[error("voice {voice} is {}/{} of a whole note too long", .by.num, .by.den)]
    Long { voice: usize, by: Fraction },
    #[error("voice {voice}, event {event} has no length, or a note without a pitch")]
    BadEvent { voice: usize, event: usize },
    #[error("voice {voice} has a tuplet that is empty, out of range or overlapping")]
    BadTuplet { voice: usize },
    /// A length that can't be written as a note value. The writer finds
    /// this, not [`SessionMeasure::check`].
    #[error("a note or rest has a length that can't be written")]
    Unwritable,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum ChoiceError {
    #[error("no part {0}")]
    NoPart(usize),
    #[error("part {part} has no measure {measure}")]
    NoMeasure { part: usize, measure: usize },
    #[error("part {part}, measure {measure} has no reading {reading}")]
    NoReading {
        part: usize,
        measure: usize,
        reading: usize,
    },
    #[error("part {part}, measure {measure}: {error}")]
    Invalid {
        part: usize,
        measure: usize,
        error: ReadingError,
    },
    #[error("part {part}: measure {measure} can't be the same as measure {to}: {reason}")]
    Unlinkable {
        part: usize,
        measure: usize,
        to: usize,
        reason: &'static str,
    },
    #[error("part {part}, measure {measure}: {reason}")]
    Unmarkable {
        part: usize,
        measure: usize,
        reason: &'static str,
    },
}

/// The chord symbols over `measure` (as built from its chosen reading),
/// each at the onset of the event it stands over: the first voice's
/// `before`-th event (counting only voice 1's if there are two voices),
/// or, over a measure rest, its place across the measure to the beat.
fn harmonies(
    chords: &[crate::RawChord],
    measure: &Measure,
    length: Rational,
    missed: &[usize],
) -> Vec<Harmony> {
    if measure.voices().is_empty() {
        return Vec::new();
    }
    let place = Place::of(measure, length, missed);
    chords
        .iter()
        .filter_map(|c| {
            let mut harmony = crate::chords::parse(&c.text)?;
            harmony.offset = place.chord(c);
            Some(harmony)
        })
        .collect()
}

/// Where in a measure (as built from its chosen reading) something
/// printed over it stands.
pub(crate) struct Place {
    /// The first voice's event onsets.
    onsets: Vec<Rational>,
    /// The second voice's, if there is one.
    lower: Vec<Rational>,
    /// Where the notes of any voice start: what can be sung on.
    notes: Vec<Rational>,
    rest_only: bool,
    two_voices: bool,
    length: Rational,
}

impl Place {
    /// `missed` are the events that nothing printed was counted against, as
    /// they weren't read ([`Reading::missed`]).
    pub(crate) fn of(measure: &Measure, length: Rational, missed: &[usize]) -> Place {
        let events = measure.voices().first().map_or(&[][..], |v| v.events());
        let mut onsets = Vec::with_capacity(events.len());
        let mut at = Rational::ZERO;
        for e in events {
            onsets.push(at);
            at = at + e.duration();
        }
        let mut notes = Vec::new();
        let mut lower = Vec::new();
        for (index, voice) in measure.voices().iter().enumerate() {
            let mut at = Rational::ZERO;
            for e in voice.events() {
                if index == 1 {
                    lower.push(at);
                }
                if matches!(e, Event::Chord { .. }) {
                    notes.push(at);
                }
                at = at + e.duration();
            }
        }
        notes.sort();
        let mut index = 0..;
        onsets.retain(|_| !index.next().is_some_and(|i| missed.contains(&i)));
        Place {
            onsets,
            lower,
            notes,
            rest_only: events.iter().all(|e| matches!(e, Event::Rest { .. })),
            two_voices: measure.voices().len() > 1,
            length,
        }
    }

    /// The onset of the `before`-th event (`before_upper`-th of voice 1
    /// if there are two), or over a measure rest, `at` across the measure
    /// to the beat.
    fn offset(&self, before: usize, before_upper: usize, at: f64) -> Rational {
        if self.rest_only || self.onsets.is_empty() {
            let quarters = (self.length.num() * 4 / self.length.den()).max(1);
            let beat = (at.clamp(0.0, 1.0) * quarters as f64).floor() as i64;
            Rational::new(beat.min(quarters - 1), 4)
        } else {
            let i = if self.two_voices {
                before_upper
            } else {
                before
            };
            self.onsets[i.min(self.onsets.len() - 1)]
        }
    }

    /// Where a hairpin's end stands: at the note or beat nearest to where
    /// it is printed between two notes. It can start under a long note, and
    /// end before the next one or at the measure's end.
    fn hairpin_end(&self, m: &crate::RawMarking) -> Rational {
        let starts = matches!(m.kind, crate::RawMarkingKind::WedgeStart { .. });
        let (from, to, past) = if self.rest_only || self.onsets.is_empty() {
            (Rational::ZERO, self.length, m.at)
        } else {
            let before = if self.two_voices {
                m.before_upper
            } else {
                m.before
            };
            let Some(i) = before.min(self.onsets.len()).checked_sub(1) else {
                return Rational::ZERO;
            };
            let next = self.onsets.get(i + 1).copied().unwrap_or(self.length);
            (self.onsets[i], next, m.past)
        };
        let value = |r: Rational| r.num() as f64 / r.den() as f64;
        let at = value(from) + past.clamp(0.0, 1.0) * (value(to) - value(from));
        let beats = (1..)
            .map(|n| Rational::new(n, 4))
            .skip_while(|&b| b <= from)
            .take_while(|&b| b < to);
        std::iter::once(from)
            .chain(beats)
            .chain([to])
            .filter(|&o| !starts || o < self.length)
            .min_by(|&a, &b| (value(a) - at).abs().total_cmp(&(value(b) - at).abs()))
            .unwrap_or(from)
    }

    /// Where a marking stands: where someone put it, else by the notes it
    /// was printed at. One put past the end (the bar has been made shorter
    /// since) goes to the last event, a hairpin's end to the bar's end.
    /// A syllable is always at a note, if there is one: the next, or the
    /// last.
    fn marking(&self, m: &crate::RawMarking) -> Rational {
        let offset = self.printed_at(m);
        if !matches!(m.kind, crate::RawMarkingKind::Lyric { .. }) {
            return offset;
        }
        let next = self.notes.iter().find(|&&n| n >= offset);
        next.or(self.notes.last()).copied().unwrap_or(offset)
    }

    fn printed_at(&self, m: &crate::RawMarking) -> Rational {
        match m.offset.and_then(Fraction::to_offset) {
            Some(offset) if offset < self.length => offset,
            Some(_)
                if matches!(
                    m.kind,
                    crate::RawMarkingKind::WedgeStop | crate::RawMarkingKind::SlurStop { .. }
                ) =>
            {
                self.length
            }
            Some(_) => self.onsets.last().copied().unwrap_or(Rational::ZERO),
            None if crate::markings::is_wedge(m) => self.hairpin_end(m),
            None if m.lower && self.two_voices => {
                let index = m.before.saturating_sub(m.before_upper);
                let at = self.lower.get(index).or(self.lower.last());
                at.copied().unwrap_or(Rational::ZERO)
            }
            None => self.offset(m.before, m.before_upper, m.at),
        }
    }

    /// Where a chord symbol stands, likewise.
    pub(crate) fn chord(&self, c: &crate::RawChord) -> Rational {
        match c.offset.and_then(Fraction::to_offset) {
            Some(offset) if offset < self.length => offset,
            Some(_) => self.onsets.last().copied().unwrap_or(Rational::ZERO),
            None => self.offset(c.before, c.before_upper, c.at),
        }
    }

    /// `markings` with their offsets and indices, in the order they'll be
    /// written: by offset, a hairpin's end before anything else at the
    /// same place and its start after.
    pub(crate) fn in_order<'a>(
        &self,
        markings: &'a [crate::RawMarking],
    ) -> Vec<(Rational, usize, &'a crate::RawMarking)> {
        use crate::RawMarkingKind as K;
        let rank = |m: &crate::RawMarking| match m.kind {
            K::WedgeStop | K::SlurStop { .. } => 0,
            K::WedgeStart { .. } | K::SlurStart { .. } => 2,
            _ => 1,
        };
        let mut sorted: Vec<_> = markings
            .iter()
            .enumerate()
            .map(|(i, m)| (self.marking(m), i, m))
            .collect();
        // A short hairpin, read with its end right after its start, still
        // reaches the next note.
        for i in 1..sorted.len() {
            let (start, _, a) = sorted[i - 1];
            let (stop, _, b) = sorted[i];
            if matches!(a.kind, K::WedgeStart { .. })
                && matches!(b.kind, K::WedgeStop)
                && b.offset.is_none()
                && stop <= start
            {
                let next = self.onsets.iter().find(|&&o| o > start);
                sorted[i].0 = next.copied().unwrap_or(self.length);
            }
        }
        sorted.sort_by(|a, b| a.0.cmp(&b.0).then(rank(a.2).cmp(&rank(b.2))));
        sorted
    }
}

/// The notes of `reading` as a measure `length` long, and their ties; a
/// measure rest if they don't fit it.
pub(crate) fn notes(
    reading: &Reading,
    length: Rational,
    attributes: MeasureAttributes,
) -> (Measure, Vec<Ties>) {
    match reading.to_voices(length) {
        Some((voices, ties)) if !voices.is_empty() => {
            match Measure::new(attributes.clone(), voices) {
                Ok(measure) => (measure, ties),
                Err(_) => (Measure::rest(length, attributes), Vec::new()),
            }
        }
        _ => (Measure::rest(length, attributes), Vec::new()),
    }
}

/// The markings over `measure` as directions, with `open` (a hairpin
/// still open from an earlier measure) kept paired: a start while one is
/// open closes it first, a stop with none open is dropped.
fn directions(
    markings: &[crate::RawMarking],
    measure: &Measure,
    length: Rational,
    missed: &[usize],
    open: &mut bool,
) -> Vec<Direction> {
    use crate::RawMarkingKind as K;
    let place = Place::of(measure, length, missed);
    let mut out = Vec::new();
    for (offset, _, m) in place.in_order(markings) {
        let kind = match &m.kind {
            K::Dynamic(d) => DirectionKind::Dynamic(d.clone()),
            K::WedgeStart { crescendo } => {
                if *open {
                    out.push(Direction {
                        offset,
                        kind: DirectionKind::WedgeStop,
                        below: m.below,
                    });
                }
                *open = true;
                DirectionKind::WedgeStart {
                    crescendo: *crescendo,
                }
            }
            K::WedgeStop => {
                if !*open {
                    continue;
                }
                *open = false;
                DirectionKind::WedgeStop
            }
            // On the notes, not beside them.
            K::SlurStart { .. } | K::SlurStop { .. } | K::Lyric { .. } => continue,
            K::Rehearsal(r) => DirectionKind::Rehearsal(r.clone()),
            K::Tempo {
                beat_den,
                dotted,
                per_minute,
            } => DirectionKind::Tempo {
                beat: Rational::new(1, (*beat_den).max(1) as i64),
                dotted: *dotted,
                per_minute: *per_minute,
            },
            K::Words(w) => DirectionKind::Words(w.clone()),
        };
        out.push(Direction {
            offset,
            kind,
            below: m.below,
        });
    }
    out
}

/// What is sung in `measure`, among its `markings`.
fn lyrics(
    markings: &[crate::RawMarking],
    measure: &Measure,
    length: Rational,
    missed: &[usize],
) -> Vec<Lyric> {
    let place = Place::of(measure, length, missed);
    let sung = place.in_order(markings).into_iter();
    sung.filter_map(|(offset, _, m)| match &m.kind {
        crate::RawMarkingKind::Lyric { verse, text, then } => Some(Lyric {
            offset,
            verse: (*verse).max(1),
            text: text.clone(),
            then: *then,
        }),
        _ => None,
    })
    .collect()
}

impl SessionMeasure {
    /// The reading taken (the default if `chosen` is out of range).
    pub fn reading(&self) -> &Reading {
        self.readings
            .get(self.chosen)
            .or_else(|| self.readings.first())
            .unwrap_or(&REST)
    }

    /// Whether to show this measure for review: recognition or the
    /// reading taken is unsure, and nobody has chosen yet.
    pub fn flagged(&self) -> bool {
        !self.reviewed && (!self.flags.is_empty() || !self.reading().flags.is_empty())
    }

    /// Whether `reading` fits this measure: every event has a length
    /// (and a note a pitch), every voice adds up to the measure's length,
    /// and its tuplets lie within it. No voices at all is a measure rest.
    pub fn check(&self, reading: &Reading) -> Result<(), ReadingError> {
        let length = self.length.to_rational().unwrap_or(Rational::ZERO);
        for (v, voice) in reading.voices.iter().enumerate() {
            let mut total = Rational::ZERO;
            for (e, event) in voice.events.iter().enumerate() {
                let (duration, pitched) = match event {
                    ReadingEvent::Rest { duration, .. } => (duration, true),
                    ReadingEvent::Notes {
                        duration, pitches, ..
                    } => (
                        duration,
                        !pitches.is_empty() && pitches.iter().all(|p| p.to_pitch().is_some()),
                    ),
                };
                let bad = ReadingError::BadEvent { voice: v, event: e };
                total = total + duration.to_rational().filter(|_| pitched).ok_or(bad)?;
            }
            if total < length {
                let by = Fraction::of(length - total);
                return Err(ReadingError::Short { voice: v, by });
            }
            if total > length {
                let by = Fraction::of(total - length);
                return Err(ReadingError::Long { voice: v, by });
            }
            if voice.to_voice(length).is_none() {
                return Err(ReadingError::BadTuplet { voice: v });
            }
        }
        Ok(())
    }
}

impl SessionPart {
    /// The key in force at each measure, in sharps (positive) or flats.
    fn keys(&self) -> Vec<i8> {
        let mut key = 0;
        self.measures
            .iter()
            .map(|m| {
                key = m.attributes.key.unwrap_or(key);
                key
            })
            .collect()
    }

    /// The measure that measure `measure` takes its reading from: the one
    /// it's the same as, through any chain of them; itself if it isn't
    /// the same as another, or the link is broken (a measure that isn't
    /// there or isn't as long, or a circle).
    pub fn source(&self, measure: usize) -> usize {
        let Some(own) = self.measures.get(measure) else {
            return measure;
        };
        let mut at = measure;
        for _ in 0..self.measures.len() {
            match self.measures[at].same_as {
                None => return at,
                Some(next)
                    if self
                        .measures
                        .get(next)
                        .is_some_and(|n| n.length == own.length) =>
                {
                    at = next;
                }
                Some(_) => return measure,
            }
        }
        measure
    }

    /// Whether to show measure `measure` for review: nobody has checked
    /// it, and recognition is unsure of the measure itself, or of the
    /// reading it plays (its source's, which counts as checked once its
    /// source is).
    pub fn flagged(&self, measure: usize) -> bool {
        let Some(m) = self.measures.get(measure) else {
            return false;
        };
        if m.reviewed {
            return false;
        }
        if !m.flags.is_empty() {
            return true;
        }
        match self.source(measure) {
            source if source == measure => m.flagged(),
            source => {
                let s = &self.measures[source];
                !s.reviewed && !s.reading().flags.is_empty()
            }
        }
    }

    /// Whether two measures look alike: as long, with the same notes and
    /// rests in the same order by their likeliest readings.
    fn alike(&self, a: usize, b: usize) -> bool {
        let (ma, mb) = (&self.measures[a], &self.measures[b]);
        ma.length == mb.length
            && SessionPart::shape(ma).is_some()
            && SessionPart::shape(ma) == SessionPart::shape(mb)
    }

    /// The reading measure `measure` plays: its own, or its source's.
    pub fn reading(&self, measure: usize) -> &Reading {
        match self.measures.get(self.source(measure)) {
            Some(m) => m.reading(),
            None => &REST,
        }
    }

    /// What a measure looks like by its likeliest reading: each voice's
    /// notes (by pitch) and rests in order, without their lengths, which
    /// are what recognition misreads, and without what was only
    /// assumed ([`Reading::missed`]). `None` for a measure rest, or one
    /// with no notes.
    fn shape(m: &SessionMeasure) -> Option<Vec<Vec<Option<&[SessionPitch]>>>> {
        let reading = m.readings.iter().find(|r| !r.by_hand)?;
        let shape: Vec<Vec<Option<&[SessionPitch]>>> = reading
            .voices
            .iter()
            .map(|v| {
                v.events
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !reading.missed.contains(i))
                    .map(|(_, e)| match e {
                        ReadingEvent::Rest { .. } => None,
                        ReadingEvent::Notes { pitches, .. } => Some(pitches.as_slice()),
                    })
                    .collect()
            })
            .collect();
        shape.iter().flatten().any(|e| e.is_some()).then_some(shape)
    }

    /// Whether two measures that are alike have the same marks at the same
    /// notes: one that has a fall where the other doesn't can't follow it.
    fn marked_alike(&self, a: usize, b: usize) -> bool {
        let marks = |i: usize| {
            let reading = self.measures[i].reading();
            let events = reading.voices.iter().flat_map(|v| {
                let read = v.events.iter().enumerate();
                read.filter(|(i, _)| !reading.missed.contains(i))
            });
            events
                .map(|(_, e)| e)
                .map(ReadingEvent::marks)
                .collect::<Vec<_>>()
        };
        marks(a) == marks(b)
    }
}

static REST: Reading = Reading {
    cost: 0.0,
    voices: Vec::new(),
    flags: Vec::new(),
    by_hand: false,
    missed: Vec::new(),
};

impl Session {
    /// Reads recognized pages, making the same repairs as
    /// [`crate::sanitize`] and keeping up to [`READINGS`] readings of
    /// every measure.
    pub fn from_pages(pages: &[RawPage]) -> Session {
        let systems: Vec<(usize, &RawSystem)> = pages
            .iter()
            .enumerate()
            .flat_map(|(page, p)| p.systems.iter().map(move |s| (page, s)))
            .collect();
        let part_count = systems
            .iter()
            .map(|(_, s)| s.part_count())
            .max()
            .unwrap_or(0)
            .max(1);

        let mut parts: Vec<Vec<SessionMeasure>> = vec![Vec::new(); part_count];
        // Each part starts in the first clef and key read for it anywhere: if
        // the first system start was unreadable, its notes are still pitched
        // in the clef that part is in, not in a default.
        let first_read = |part: usize| {
            let raws = systems
                .iter()
                .filter_map(|(_, s)| s.staff_of(part))
                .flat_map(|s| &s.measures);
            let clef = raws.clone().find_map(|r| r.clef).map(RawClef::to_clef);
            let key = raws.filter_map(|r| r.key).find_map(|k| Key::new(k).ok());
            (clef, key)
        };
        let initial: Vec<(Option<Clef>, Option<Key>)> = (0..part_count).map(first_read).collect();
        let mut clefs: Vec<Option<Clef>> = initial.iter().map(|i| i.0).collect();
        let mut keys: Vec<Option<Key>> = initial.iter().map(|i| i.1).collect();
        let mut time: Option<Time> = None;
        let guessed_time = time_by_rhythm(
            &systems
                .iter()
                .map(|&(_, system)| system)
                .collect::<Vec<_>>(),
        );
        let first_time = guessed_time.unwrap_or_else(four_four);

        for (system_index, &(page, system)) in systems.iter().enumerate() {
            let positions = system
                .staves
                .iter()
                .map(|s| s.measures.len())
                .max()
                .unwrap_or(0)
                .max(1);
            for position in 0..positions {
                let raws: Vec<Option<&RawMeasure>> = (0..part_count)
                    .map(|p| system.staff_of(p).and_then(|s| s.measures.get(position)))
                    .collect();
                // Parts that rest here, their staves left out.
                let left_out: Vec<bool> = (0..part_count).map(|p| system.leaves_out(p)).collect();

                let (read_time, time_disputed) = consensus_time(&raws);
                let time_changed = read_time.is_some_and(|t| Some(t) != time);
                if read_time.is_some() {
                    time = read_time;
                }
                let current_time = time.unwrap_or(first_time);
                let length = current_time.measure_length();

                let count = raws
                    .iter()
                    .flatten()
                    .filter_map(|r| r.multi_rest)
                    .filter(|&c| c >= 2)
                    .max()
                    .unwrap_or(1);
                let shared_rest = count >= 2
                    && raws
                        .iter()
                        .zip(&left_out)
                        .all(|(r, &out)| out || r.is_some_and(|r| r.multi_rest == Some(count)));
                // The barlines and signs are the same for every staff.
                let form = raws.iter().flatten().next().map(|r| r.structure.clone());

                for (part, raw) in raws.iter().enumerate() {
                    let mut flags = Vec::new();
                    let mut flag = |f: Flag| {
                        if !flags.contains(&f) {
                            flags.push(f);
                        }
                    };
                    let mut attributes = MeasureAttributes::default();
                    match raw {
                        None if left_out[part] => {}
                        None => flag(Flag::MissingMeasure),
                        Some(raw) => {
                            if raw.uncertain {
                                flag(Flag::UncertainBarline);
                            }
                            if raw.count_uncertain {
                                flag(Flag::MultiRestCount);
                            }
                            if raw.unread {
                                flag(Flag::NothingRecognized);
                            }
                        }
                    }
                    if !left_out[part]
                        && (time_disputed
                            || (guessed_time.is_some() && system_index == 0 && position == 0))
                    {
                        flag(Flag::DisputedTime);
                    }

                    if let Some(raw) = raw {
                        if let Some(clef) = raw.clef.map(RawClef::to_clef) {
                            if clefs[part] != Some(clef) {
                                attributes.clef = Some(clef);
                                clefs[part] = Some(clef);
                            }
                        } else if position == 0 {
                            flag(Flag::UnreadClef);
                        }
                        if let Some(key) = raw.key.and_then(|k| Key::new(k).ok()) {
                            if keys[part] != Some(key) {
                                attributes.key = Some(key);
                                keys[part] = Some(key);
                            }
                        }
                        if raw.multi_rest.is_some_and(|c| !shared_rest || c < 2) {
                            flag(Flag::MultiRestCount);
                        }
                        if raw.time.is_some_and(|(b, t)| {
                            read_time
                                .is_none_or(|r| (r.beats() as u32, r.beat_type() as u32) != (b, t))
                        }) {
                            flag(Flag::DisputedTime);
                        }
                    }
                    if time_changed {
                        attributes.time = Some(current_time);
                    }

                    // The notes and rests read, if they can be made to
                    // fill the measure; otherwise a measure rest, flagged.
                    // A repeat sign: the measures it repeats, read again.
                    let repeated = raw
                        .and_then(|r| r.repeat)
                        .filter(|&n| n > 0 && !shared_rest)
                        .and_then(|n| {
                            let earlier = parts[part].len().checked_sub(n as usize)?;
                            let source = &parts[part][earlier];
                            (source.length == Fraction::of(length)
                                && source.count == 1
                                && !source.multi_rest)
                                .then(|| (source.readings.clone(), source.chosen))
                        });
                    let readings = match raw.filter(|r| !r.events.is_empty() && !shared_rest) {
                        _ if repeated.is_some() => {
                            repeated.clone().map(|r| r.0).unwrap_or_default()
                        }
                        Some(r) => {
                            let clef = clefs[part].unwrap_or_else(Clef::treble);
                            let key = keys[part].unwrap_or_else(Key::c_major);
                            let (default, others) =
                                music::measure_readings(&r.events, length, clef, key, READINGS);
                            let fallback = Reading {
                                flags: vec![Flag::RestFallback],
                                ..REST.clone()
                            };
                            let guessed = default.as_ref().is_some_and(|v| v.guessed);
                            let default = default.as_ref().map_or(fallback.clone(), reading_of);
                            // A guessed rhythm may be worse than nothing:
                            // the measure rest stays on offer.
                            let mut readings: Vec<Reading> = std::iter::once(default)
                                .chain(others.iter().map(reading_of))
                                .take(READINGS)
                                .collect();
                            if guessed {
                                readings.truncate(READINGS - 1);
                                readings.push(fallback);
                            }
                            // An empty bar is always on offer.
                            if !readings.iter().any(|r| r.voices.is_empty()) {
                                readings.push(REST.clone());
                            }
                            readings
                        }
                        None => vec![REST.clone()],
                    };

                    parts[part].push(SessionMeasure {
                        location: raw
                            .and_then(|r| r.bounds)
                            .map(|bounds| Location { page, bounds }),
                        attributes: Attributes::of(&attributes),
                        length: Fraction::of(length),
                        new_system: position == 0 && system_index > 0,
                        count,
                        multi_rest: shared_rest,
                        flags,
                        readings,
                        chosen: repeated.map_or(0, |r| r.1),
                        reviewed: false,
                        chords: raw.map(|r| r.chords.clone()).unwrap_or_default(),
                        structure: raw
                            .map(|r| r.structure.clone())
                            .or_else(|| form.clone().filter(|_| left_out[part]))
                            .unwrap_or_default(),
                        markings: raw.map(|r| r.markings.clone()).unwrap_or_default(),
                        marked_by_hand: false,
                        same_as: None,
                        auto_linked: false,
                        keep_apart: false,
                    });
                }
            }
        }

        if parts[0].is_empty() {
            for part in &mut parts {
                part.push(SessionMeasure {
                    location: None,
                    attributes: Attributes::default(),
                    length: Fraction::of(four_four().measure_length()),
                    new_system: false,
                    count: 1,
                    multi_rest: false,
                    flags: vec![Flag::NothingRecognized],
                    readings: vec![REST.clone()],
                    chosen: 0,
                    reviewed: false,
                    chords: Vec::new(),
                    structure: crate::RawStructure::default(),
                    markings: Vec::new(),
                    marked_by_hand: false,
                    same_as: None,
                    auto_linked: false,
                    keep_apart: false,
                });
            }
        }

        // A part's first measure states clef, key and time.
        for (index, measures) in parts.iter_mut().enumerate() {
            let given = &mut measures[0].attributes;
            let clef = given
                .clef
                .and_then(SessionClef::to_clef)
                .or(initial[index].0)
                .unwrap_or_else(Clef::treble);
            let key = given
                .key
                .and_then(|k| Key::new(k).ok())
                .or(initial[index].1)
                .unwrap_or_else(Key::c_major);
            let time = given
                .time
                .and_then(|(b, t)| Time::new(b, t).ok())
                .unwrap_or(first_time);
            *given = Attributes::of(&MeasureAttributes {
                clef: Some(clef),
                key: Some(key),
                time: Some(time),
            });
        }

        Session {
            parts: parts
                .into_iter()
                .enumerate()
                .map(|(i, measures)| SessionPart {
                    name: format!("Part {}", i + 1),
                    label: None,
                    instrument: None,
                    transposition: None,
                    joined: false,
                    measures,
                })
                .collect(),
            instrument: None,
            heading: pages
                .iter()
                .find(|p| !p.systems.is_empty())
                .map(|p| p.heading.clone())
                .unwrap_or_default(),
        }
    }

    /// What `part` is played on, by name.
    pub fn instrument_of(&self, part: usize) -> Option<&str> {
        match self.parts.as_slice() {
            [_] if part == 0 => self.instrument.as_deref(),
            parts => parts.get(part)?.instrument.as_deref(),
        }
    }

    /// Sets what `part` is played on; nothing if there is no such part.
    pub fn set_instrument_of(&mut self, part: usize, instrument: Option<String>) {
        match self.parts.as_mut_slice() {
            [_] if part == 0 => self.instrument = instrument,
            parts => {
                if let Some(part) = parts.get_mut(part) {
                    part.instrument = instrument;
                }
            }
        }
    }

    /// Takes who plays from `earlier`, this session before its bars
    /// changed: its part `of[i]` is now part `i`.
    pub fn keep_players(&mut self, earlier: &Session, of: impl IntoIterator<Item = usize>) {
        let mut previous = None;
        for (now, before) in of.into_iter().enumerate().take(self.parts.len()) {
            let instrument = earlier.instrument_of(before).map(str::to_string);
            self.set_instrument_of(now, instrument);
            let earlier = earlier.parts.get(before);
            self.parts[now].label = earlier.and_then(|p| p.label.clone());
            self.parts[now].transposition = earlier.and_then(|p| p.transposition.clone());
            // Still, if it follows the same part.
            let after = previous.is_some_and(|p| p + 1 == before);
            self.parts[now].joined = after && earlier.is_some_and(|p| p.joined);
            previous = Some(before);
        }
    }

    /// Who plays each part.
    pub fn players(&self) -> Vec<Player> {
        let parts = self.parts.iter().enumerate();
        parts
            .map(|(i, part)| Player {
                name: part.label.clone(),
                instrument: self.instrument_of(i).map(str::to_string),
                transposition: part.transposition.clone(),
                joined: part.joined,
            })
            .collect()
    }

    /// Sets who plays each part; nothing is known of those not in `players`.
    pub fn set_players(&mut self, players: &[Player]) {
        for part in 0..self.parts.len() {
            let player = players.get(part).cloned().unwrap_or_default();
            self.set_instrument_of(part, player.instrument);
            self.parts[part].label = player.name;
            self.parts[part].transposition = player.transposition;
            self.parts[part].joined = part > 0 && player.joined;
        }
    }

    /// Takes reading `reading` of `part`'s measure `measure` (counting
    /// measures as seen on the page), and marks it reviewed.
    pub fn choose(
        &mut self,
        part: usize,
        measure: usize,
        reading: usize,
    ) -> Result<(), ChoiceError> {
        let m = self.measure_mut(part, measure)?;
        if reading >= m.readings.len() {
            return Err(ChoiceError::NoReading {
                part,
                measure,
                reading,
            });
        }
        m.chosen = reading;
        m.reviewed = true;
        Ok(())
    }

    /// Takes `reading`, written by hand, for `part`'s measure `measure`,
    /// if it fits ([`SessionMeasure::check`]), and marks the measure
    /// reviewed. It replaces the reading written by hand before, if any,
    /// else comes after the recognized ones. Returns its index.
    pub fn edit(
        &mut self,
        part: usize,
        measure: usize,
        mut reading: Reading,
    ) -> Result<usize, ChoiceError> {
        let m = self.measure_mut(part, measure)?;
        m.check(&reading).map_err(|error| ChoiceError::Invalid {
            part,
            measure,
            error,
        })?;
        reading.cost = 0.0;
        reading.flags.clear();
        reading.by_hand = true;
        reading.missed.clear();
        let index = match m.readings.iter().position(|r| r.by_hand) {
            Some(i) => {
                m.readings[i] = reading;
                i
            }
            None => {
                m.readings.push(reading);
                m.readings.len() - 1
            }
        };
        m.chosen = index;
        m.reviewed = true;
        Ok(index)
    }

    fn measure_mut(
        &mut self,
        part: usize,
        measure: usize,
    ) -> Result<&mut SessionMeasure, ChoiceError> {
        self.parts
            .get_mut(part)
            .ok_or(ChoiceError::NoPart(part))?
            .measures
            .get_mut(measure)
            .ok_or(ChoiceError::NoMeasure { part, measure })
    }

    /// Takes the choices made in `earlier`, a session of the same pages
    /// before the bars were corrected, for every measure that is still the
    /// same: in the same place (its line may have been made taller or
    /// shorter), with the same recognized readings. A
    /// reading written by hand comes along. Where only the key changed,
    /// the readings are the same ones in the new key, and one written by
    /// hand is put in it too.
    pub fn keep_choices(&mut self, earlier: &Session) {
        let recognized = |m: &SessionMeasure| -> Vec<Reading> {
            m.readings.iter().filter(|r| !r.by_hand).cloned().collect()
        };
        let same_place = |a: &SessionMeasure, b: &SessionMeasure| matches!((a.location, b.location), (Some(a), Some(b)) if a.same_place(&b));
        let earlier_keys: Vec<Vec<i8>> = earlier.parts.iter().map(|p| p.keys()).collect();
        for (index, part) in self.parts.iter_mut().enumerate() {
            let keys = part.keys();
            // The measures there were, as (part, measure): this part's
            // first, then the others', as a staff may since have been given
            // to another part.
            let own = |&(p, _): &(usize, &SessionPart)| p == index;
            let (own, others): (Vec<_>, Vec<_>) = earlier.parts.iter().enumerate().partition(own);
            let old: Vec<((usize, usize), &SessionMeasure)> = own
                .into_iter()
                .chain(others)
                .flat_map(|(p, part)| {
                    let measures = part.measures.iter().enumerate();
                    measures.map(move |(i, m)| ((p, i), m))
                })
                .filter(|(_, m)| m.reviewed || m.marked_by_hand || m.keep_apart)
                .collect();
            // A link carries over if what it links to is still there, by
            // its place on the page.
            let now_at = |p: usize, linked: usize, length: Fraction| {
                let to = earlier.parts[p].measures.get(linked)?;
                part.measures
                    .iter()
                    .position(|n| same_place(n, to) && n.length == length)
            };
            let kept: Vec<_> = part
                .measures
                .iter()
                .enumerate()
                .filter_map(|(i, m)| {
                    let &((p, at), same) = old
                        .iter()
                        .find(|(_, o)| o.reviewed && same_place(o, m) && o.length == m.length)?;
                    let (from, to) = (earlier_keys[p][at], keys[i]);
                    let mut readings = recognized(m);
                    let unchanged = if from == to {
                        recognized(same) == readings
                    } else {
                        let (was, is) = (recognized(same), &readings);
                        was.len() == is.len()
                            && was.iter().zip(is).all(|(a, b)| a.same_but_for_key(b))
                    };
                    if !unchanged {
                        return None;
                    }
                    // Written by hand: always after the recognized ones.
                    readings.extend(same.readings.iter().filter(|r| r.by_hand).map(|r| {
                        let mut r = r.clone();
                        r.change_key(from, to);
                        r
                    }));
                    let link = same
                        .same_as
                        .and_then(|to| now_at(p, to, m.length))
                        .filter(|&to| to != i);
                    Some((i, readings, same.chosen, link))
                })
                .collect();
            for (i, readings, chosen, link) in kept {
                let m = &mut part.measures[i];
                m.readings = readings;
                m.chosen = chosen;
                m.reviewed = true;
                m.same_as = link;
            }
            for m in &mut part.measures {
                // Markings someone changed stay as they made them.
                if let Some((_, o)) = old
                    .iter()
                    .find(|(_, o)| o.marked_by_hand && same_place(o, m))
                {
                    m.markings = o.markings.clone();
                    m.chords = o.chords.clone();
                    m.marked_by_hand = true;
                }
                // Measures someone unlinked stay apart, checked or not.
                m.keep_apart |= old.iter().any(|(_, o)| o.keep_apart && same_place(o, m));
            }
        }
    }

    /// Makes `part`'s measure `measure` play the same as measure `to`
    /// (or what that one is the same as), and marks it reviewed. They
    /// must be as long, and neither a multi-bar rest.
    pub fn link(&mut self, part: usize, measure: usize, to: usize) -> Result<(), ChoiceError> {
        self.measure_mut(part, measure)?;
        self.measure_mut(part, to)?;
        let p = &self.parts[part];
        let unlinkable = |reason| {
            Err(ChoiceError::Unlinkable {
                part,
                measure,
                to,
                reason,
            })
        };
        let source = p.source(to);
        let (m, other) = (&p.measures[measure], &p.measures[to]);
        if m.length != other.length {
            return unlinkable("they aren't as long");
        }
        if m.count > 1 || other.count > 1 {
            return unlinkable("one is a multi-bar rest");
        }
        if source == measure {
            return unlinkable("that one is the same as this one");
        }
        let m = &mut self.parts[part].measures[measure];
        m.same_as = Some(source);
        m.auto_linked = false;
        m.reviewed = true;
        Ok(())
    }

    /// Makes `part`'s measure `measure` play its own reading again.
    /// Makes `part`'s measure `measure` play its own reading again, and
    /// keeps it from being linked automatically again.
    pub fn unlink(&mut self, part: usize, measure: usize) -> Result<(), ChoiceError> {
        let m = self.measure_mut(part, measure)?;
        m.same_as = None;
        m.auto_linked = false;
        m.keep_apart = true;
        Ok(())
    }

    /// Links the measures that surely play the same, none of them checked
    /// by anyone yet, kept apart, or linked already; returns how many.
    /// Among measures that look alike (as [`Session::lookalikes`]) and
    /// have the same articulations and other marks:
    ///
    /// - if those whose rhythm recognition is sure of are at least two
    ///   and read exactly the same, the others follow the first of them:
    ///   a riff read cleanly six times fixes the two times it wasn't;
    /// - otherwise, if they all read exactly the same, they follow the
    ///   first, which changes nothing but where a fix applies.
    ///
    /// Measures that look alike but read differently where recognition
    /// is sure are left alone: their rhythm may well differ.
    pub fn link_lookalikes(&mut self) -> usize {
        let mut linked = 0;
        for part in &mut self.parts {
            let open: Vec<usize> = (0..part.measures.len())
                .filter(|&i| {
                    let m = &part.measures[i];
                    m.same_as.is_none() && !m.keep_apart && !m.reviewed && m.count == 1
                })
                .collect();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for &i in &open {
                match groups
                    .iter_mut()
                    .find(|g| part.alike(g[0], i) && part.marked_alike(g[0], i))
                {
                    Some(group) => group.push(i),
                    None if SessionPart::shape(&part.measures[i]).is_some() => groups.push(vec![i]),
                    None => {}
                }
            }
            for group in groups.into_iter().filter(|g| g.len() >= 2) {
                let music = |i: usize| &part.measures[i].reading().voices;
                // Sure of the rhythm, that is: a clef or barline recognition
                // was unsure of says nothing about it.
                let sure: Vec<usize> = group
                    .iter()
                    .copied()
                    .filter(|&i| part.measures[i].reading().flags.is_empty())
                    .collect();
                let source = if sure.len() >= 2 && sure.iter().all(|&i| music(i) == music(sure[0]))
                {
                    sure[0]
                } else if group.iter().all(|&i| music(i) == music(group[0])) {
                    group[0]
                } else {
                    continue;
                };
                for i in group.into_iter().filter(|&i| i != source) {
                    let m = &mut part.measures[i];
                    m.same_as = Some(source);
                    m.auto_linked = true;
                    linked += 1;
                }
            }
        }
        linked
    }

    /// The other measures of `part` that look like measure `measure`
    /// (as long, with the same notes and rests in the same order by
    /// their likeliest readings, whatever their lengths), and don't
    /// already play the same. None for a measure rest.
    pub fn lookalikes(&self, part: usize, measure: usize) -> Vec<usize> {
        let Some(p) = self.parts.get(part) else {
            return Vec::new();
        };
        let Some(m) = p.measures.get(measure) else {
            return Vec::new();
        };
        let Some(shape) = SessionPart::shape(m) else {
            return Vec::new();
        };
        let source = p.source(measure);
        p.measures
            .iter()
            .enumerate()
            .filter(|&(i, o)| {
                i != measure
                    && o.length == m.length
                    && o.count == 1
                    && p.source(i) != source
                    && SessionPart::shape(o).as_ref() == Some(&shape)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Applies [`Session::choose`] for each choice in turn, stopping at
    /// the first that doesn't fit.
    pub fn apply(&mut self, choices: &[Choice]) -> Result<(), ChoiceError> {
        choices
            .iter()
            .try_for_each(|c| self.choose(c.part, c.measure, c.reading))
    }

    /// The measures to show for review, as (part, measure).
    pub fn flagged(&self) -> Vec<(usize, usize)> {
        self.parts
            .iter()
            .enumerate()
            .flat_map(|(p, part)| {
                (0..part.measures.len())
                    .filter(move |&i| part.flagged(i))
                    .map(move |i| (p, i))
            })
            .collect()
    }

    /// The score with the readings chosen. Always a valid score: a
    /// reading that doesn't pass the IR's checks (from a hand-edited
    /// file, say) becomes a measure rest, and if the score still can't
    /// be built, it is the bare skeleton of the same shape.
    pub fn score(&self) -> Score {
        let part_count = self.parts.len().max(1);
        let built: Option<Vec<_>> = self
            .parts
            .iter()
            .map(|part| {
                let mut measures: Vec<Measure> = Vec::new();
                let mut ties: Vec<Vec<Ties>> = Vec::new();
                // Which of the score's measures each of the page's is.
                let mut places: Vec<usize> = Vec::new();
                let mut wedge_open = false;
                for (index, m) in part.measures.iter().enumerate() {
                    let length = m.length.to_rational()?;
                    let attributes = m.attributes.to_attributes();
                    let reading = part.reading(index);
                    let (mut first, measure_ties) = notes(reading, length, attributes);
                    let harmonies = harmonies(&m.chords, &first, length, &reading.missed);
                    first = first.with_harmonies(harmonies);
                    let directions = directions(
                        &m.markings,
                        &first,
                        length,
                        &reading.missed,
                        &mut wedge_open,
                    );
                    first = first.with_directions(directions);
                    let lyrics = lyrics(&m.markings, &first, length, &reading.missed);
                    first = first.with_lyrics(lyrics);
                    let count = m.count.max(1);
                    let (start, end) = m.structure.split();
                    first = first.with_structure(if count > 1 {
                        start
                    } else {
                        m.structure.to_structure()
                    });
                    if m.multi_rest && count >= 2 {
                        first = first.with_multi_rest(count);
                    }
                    if m.new_system {
                        first = first.with_new_system();
                    }
                    if part.flagged(index) {
                        first = first.with_flag();
                    }
                    places.push(measures.len());
                    measures.push(first);
                    ties.push(measure_ties);
                    ties.extend((1..count).map(|_| Vec::new()));
                    measures.extend((1..count).map(|i| {
                        let mut rest = Measure::rest(length, MeasureAttributes::default());
                        if i + 1 == count {
                            rest = rest.with_structure(end.clone());
                        }
                        if m.multi_rest {
                            rest
                        } else {
                            rest.with_flag()
                        }
                    }));
                }
                if measures.is_empty() {
                    return None;
                }
                // A hairpin never closed is left out (its start dropped).
                if wedge_open {
                    if let Some(at) = measures.iter().rposition(|m| {
                        m.directions()
                            .iter()
                            .any(|d| matches!(d.kind, DirectionKind::WedgeStart { .. }))
                    }) {
                        let measure = measures[at].clone();
                        let mut directions = measure.directions().to_vec();
                        if let Some(k) = directions
                            .iter()
                            .rposition(|d| matches!(d.kind, DirectionKind::WedgeStart { .. }))
                        {
                            directions.remove(k);
                        }
                        measures[at] = measure.with_directions(directions);
                    }
                }
                let mut builder = PartBuilder::new();
                link_ties(&mut measures, &ties, &mut builder.ties);
                for slur in part.slurs() {
                    let slur = Slur {
                        from: (places[slur.from.0], slur.from.1),
                        to: (places[slur.to.0], slur.to.1),
                        ..slur
                    };
                    link_slur(&mut measures, slur, &mut builder.slurs);
                }
                builder.finish(part.name.clone(), measures).ok()
            })
            .collect();

        built
            .and_then(|parts| Score::new(parts).ok())
            .unwrap_or_else(|| {
                let names: Vec<String> = (1..=part_count).map(|i| format!("Part {i}")).collect();
                skeleton(&names, 1, Key::c_major(), four_four())
                    .expect("a one-measure skeleton is always valid")
            })
            .with_heading(self.heading.clone())
    }
}

/// A reading of what [`music::measure_readings`] found.
fn reading_of(voices: &MeasureVoices) -> Reading {
    let mut flags = Vec::new();
    if voices.guessed {
        flags.push(Flag::GuessedRhythm);
    } else if voices.uncertain {
        flags.push(Flag::PaddedVoice);
    }
    // A measure that needed tuplets nobody printed a number at is worth a
    // look; one with the number is read as surely as any other.
    if voices.inferred_tuplets {
        flags.push(Flag::InferredTuplet);
    }
    Reading {
        cost: voices.cost,
        voices: voices
            .voices
            .iter()
            .zip(&voices.ties)
            .map(|(voice, ties)| ReadingVoice::of(voice, ties))
            .collect(),
        flags,
        by_hand: false,
        missed: voices.missed.clone(),
    }
}

impl Reading {
    /// The same notes and rhythm as `other`, whatever their sharps and
    /// flats.
    fn same_but_for_key(&self, other: &Reading) -> bool {
        let plain = |r: &Reading| {
            let mut r = r.clone();
            for p in r
                .voices
                .iter_mut()
                .flat_map(|v| &mut v.events)
                .flat_map(ReadingEvent::pitches_mut)
            {
                p.alter = 0;
            }
            r
        };
        plain(self) == plain(other)
    }

    /// Puts it in another key, as if the key signature before it were
    /// changed: the notes that follow the key follow the new one, those
    /// with an accidental (or after one on their line) keep it.
    fn change_key(&mut self, from: i8, to: i8) {
        if from == to {
            return;
        }
        // The notes in the order they sound: an accidental holds for all
        // voices.
        let mut order = Vec::new();
        for (v, voice) in self.voices.iter().enumerate() {
            let mut at = Rational::ZERO;
            for (e, event) in voice.events.iter().enumerate() {
                order.push((at, v, e));
                let (ReadingEvent::Rest { duration, .. } | ReadingEvent::Notes { duration, .. }) =
                    event;
                at = at + duration.to_rational().unwrap_or(Rational::ZERO);
            }
        }
        order.sort();
        let mut held: Vec<(StepName, i8)> = Vec::new();
        for (_, v, e) in order {
            let ReadingEvent::Notes { pitches, tied, .. } = &mut self.voices[v].events[e] else {
                continue;
            };
            for p in pitches {
                let Some(step) = p.to_pitch().map(|p| p.step()) else {
                    continue;
                };
                let line = (p.step, p.octave);
                if held.contains(&line) {
                    continue;
                }
                if p.alter != music::key_alter(step, from) {
                    held.push(line);
                    continue;
                }
                let alter = music::key_alter(step, to);
                for t in tied.iter_mut().filter(|t| **t == *p) {
                    t.alter = alter;
                }
                p.alter = alter;
            }
        }
    }

    /// The IR voices and their ties, if every one passes the IR's checks.
    fn to_voices(&self, length: Rational) -> Option<(Vec<Voice>, Vec<Ties>)> {
        self.voices.iter().map(|v| v.to_voice(length)).collect()
    }
}

impl ReadingEvent {
    fn marks(&self) -> &[Mark] {
        match self {
            ReadingEvent::Rest { marks, .. } | ReadingEvent::Notes { marks, .. } => marks,
        }
    }

    /// Its pitches, those tied on among them; none for a rest.
    fn pitches_mut(&mut self) -> Vec<&mut SessionPitch> {
        match self {
            ReadingEvent::Rest { .. } => Vec::new(),
            ReadingEvent::Notes { pitches, tied, .. } => pitches.iter_mut().chain(tied).collect(),
        }
    }
}

impl ReadingVoice {
    fn of(voice: &Voice, ties: &Ties) -> ReadingVoice {
        let none = Vec::new();
        let events = voice
            .events()
            .iter()
            .enumerate()
            .map(|(i, event)| match event {
                Event::Rest { duration, marks } => ReadingEvent::Rest {
                    duration: Fraction::of(*duration),
                    marks: marks.clone(),
                },
                Event::Chord {
                    notes,
                    duration,
                    marks,
                    ..
                } => ReadingEvent::Notes {
                    duration: Fraction::of(*duration),
                    pitches: notes.iter().map(|n| SessionPitch::of(n.pitch)).collect(),
                    tied: ties
                        .get(i)
                        .unwrap_or(&none)
                        .iter()
                        .map(|&p| SessionPitch::of(p))
                        .collect(),
                    slash: notes.iter().all(|n| n.slash),
                    cross: notes.iter().all(|n| n.cross),
                    marks: marks.clone(),
                },
            })
            .collect();
        ReadingVoice {
            events,
            tuplets: voice
                .tuplets()
                .iter()
                .map(|t| TupletSpan {
                    first: t.first,
                    last: t.last,
                    actual: t.actual,
                    normal: t.normal,
                })
                .collect(),
        }
    }

    fn to_voice(&self, length: Rational) -> Option<(Voice, Ties)> {
        let mut ties: Ties = Vec::with_capacity(self.events.len());
        let mut events = Vec::with_capacity(self.events.len());
        for event in &self.events {
            match event {
                ReadingEvent::Rest { duration, marks } => {
                    let rest = Event::rest(duration.to_rational()?);
                    events.push(rest.with_marks(marks.clone()));
                    ties.push(Vec::new());
                }
                ReadingEvent::Notes {
                    duration,
                    pitches,
                    tied,
                    slash,
                    cross,
                    marks,
                } => {
                    let heads: Vec<NoteHead> = pitches
                        .iter()
                        .map(|p| {
                            p.to_pitch().map(|pitch| NoteHead {
                                slash: *slash,
                                cross: *cross,
                                ..NoteHead::new(pitch)
                            })
                        })
                        .collect::<Option<_>>()?;
                    if heads.is_empty() {
                        return None;
                    }
                    let chord = Event::chord(heads, duration.to_rational()?);
                    events.push(chord.with_marks(marks.clone()));
                    ties.push(tied.iter().map(|p| p.to_pitch()).collect::<Option<_>>()?);
                }
            }
        }
        let tuplets = self
            .tuplets
            .iter()
            .map(|t| Tuplet {
                first: t.first,
                last: t.last,
                actual: t.actual,
                normal: t.normal,
            })
            .collect();
        let voice = Voice::with_tuplets(events, length, tuplets).ok()?;
        Some((voice, ties))
    }
}

impl Fraction {
    pub(crate) fn of(r: Rational) -> Fraction {
        Fraction {
            num: r.num(),
            den: r.den(),
        }
    }

    /// The duration, if it is a positive one.
    pub(crate) fn to_rational(self) -> Option<Rational> {
        self.to_offset().filter(Rational::is_positive)
    }

    /// The place in a measure, if it isn't before its start.
    pub(crate) fn to_offset(self) -> Option<Rational> {
        (self.den > 0 && self.num >= 0).then(|| Rational::new(self.num, self.den))
    }
}

const STEPS: [(StepName, Step); 7] = [
    (StepName::C, Step::C),
    (StepName::D, Step::D),
    (StepName::E, Step::E),
    (StepName::F, Step::F),
    (StepName::G, Step::G),
    (StepName::A, Step::A),
    (StepName::B, Step::B),
];

impl SessionPitch {
    fn of(p: Pitch) -> SessionPitch {
        let step = STEPS
            .iter()
            .find(|(_, s)| *s == p.step())
            .map_or(StepName::C, |(n, _)| *n);
        SessionPitch {
            step,
            alter: p.alter(),
            octave: p.octave(),
        }
    }

    fn to_pitch(self) -> Option<Pitch> {
        let (_, step) = STEPS.iter().find(|(n, _)| *n == self.step)?;
        Pitch::new(*step, self.alter, self.octave).ok()
    }
}

const SIGNS: [(SignName, ClefSign); 4] = [
    (SignName::G, ClefSign::G),
    (SignName::F, ClefSign::F),
    (SignName::C, ClefSign::C),
    (SignName::Percussion, ClefSign::Percussion),
];

impl SessionClef {
    fn of(c: Clef) -> SessionClef {
        let sign = SIGNS
            .iter()
            .find(|(_, s)| *s == c.sign())
            .map_or(SignName::G, |(n, _)| *n);
        SessionClef {
            sign,
            line: c.line(),
            octave_change: c.octave_change(),
        }
    }

    fn to_clef(self) -> Option<Clef> {
        let (_, sign) = SIGNS.iter().find(|(n, _)| *n == self.sign)?;
        Clef::new(*sign, self.line, self.octave_change).ok()
    }
}

impl Attributes {
    fn of(a: &MeasureAttributes) -> Attributes {
        Attributes {
            clef: a.clef.map(SessionClef::of),
            key: a.key.map(|k| k.fifths()),
            time: a.time.map(|t| (t.beats(), t.beat_type())),
        }
    }

    /// The IR attributes; a value that can't be represented is left out.
    fn to_attributes(self) -> MeasureAttributes {
        MeasureAttributes {
            clef: self.clef.and_then(SessionClef::to_clef),
            key: self.key.and_then(|k| Key::new(k).ok()),
            time: self.time.and_then(|(b, t)| Time::new(b, t).ok()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arb::arb_page;
    use crate::{RawEvent, RawEventKind, RawHead, RawStaff};
    use proptest::prelude::*;

    fn xml(score: &Score) -> String {
        let verified = transcribr_musicxml::write_verified(score);
        assert!(!verified.fell_back_to_skeleton);
        verified.musicxml
    }

    /// One part, one measure of four events, each a quarter or (dearer)
    /// an eighth: alternatives with an eighth don't add up, so the
    /// readings differ in which note is a half.
    fn ambiguous() -> Vec<RawPage> {
        let event = |position, half_cost| RawEvent {
            marks: Vec::new(),
            kind: RawEventKind::Notes(vec![RawHead::plain(position)]),
            durations: vec![(Rational::QUARTER, 0.0), (Rational::HALF, half_cost)],
            voice: None,
            tuplet: None,
            x: 0,
        };
        let measure = RawMeasure {
            clef: Some(RawClef::Treble),
            key: Some(0),
            time: Some((5, 4)),
            bounds: Some(Bounds {
                x0: 10,
                y0: 20,
                x1: 300,
                y1: 60,
            }),
            events: vec![event(0, 1.0), event(2, 2.0), event(4, 3.0), event(6, 4.0)],
            ..Default::default()
        };
        vec![
            RawPage::default(),
            RawPage {
                heading: Default::default(),
                systems: vec![RawSystem {
                    staves: vec![RawStaff {
                        measures: vec![measure],
                    }],
                    parts: Vec::new(),
                }],
            },
        ]
    }

    #[test]
    fn a_missed_rest_leaves_the_chords_at_their_notes() {
        let mut pages = ambiguous();
        let measure = &mut pages[1].systems[0].staves[0].measures[0];
        // Four quarters in 5/4, the third beat's rest not read, and a
        // chord over the note after it.
        for (event, x) in measure.events.iter_mut().zip([100, 200, 400, 500]) {
            event.durations = vec![(Rational::QUARTER, 0.0)];
            event.x = x;
        }
        measure.chords = vec![crate::RawChord {
            text: "C7".into(),
            before: 2,
            before_upper: 2,
            at: 0.6,
            offset: None,
        }];
        let session = Session::from_pages(&pages);
        assert_eq!(session.parts[0].measures[0].reading().missed, [2]);
        let xml = xml(&session.score());
        let (before, _) = xml.split_once("<harmony").unwrap();
        assert_eq!(before.matches("<note").count(), 3);
    }

    #[test]
    fn readings_are_ranked_and_distinct() {
        let session = Session::from_pages(&ambiguous());
        let measure = &session.parts[0].measures[0];
        assert_eq!(
            measure.location,
            Some(Location {
                page: 1,
                bounds: Bounds {
                    x0: 10,
                    y0: 20,
                    x1: 300,
                    y1: 60
                }
            })
        );
        let costs: Vec<f64> = measure.readings.iter().map(|r| r.cost).collect();
        assert_eq!(costs, vec![1.0, 2.3, 3.0, 0.0]);
        // The last is an empty bar, always on offer.
        assert!(measure.readings[3].voices.is_empty());
        let half_at = |r: &Reading| {
            r.voices[0]
                .events
                .iter()
                .position(|e| matches!(e, ReadingEvent::Notes { duration, .. } if *duration == Fraction { num: 1, den: 2 }))
        };
        let halves: Vec<_> = measure.readings[..3].iter().map(half_at).collect();
        assert_eq!(halves, vec![Some(0), Some(1), Some(2)]);
        assert!(!measure.flagged());
    }

    #[test]
    fn a_choice_changes_the_score_and_marks_the_measure_reviewed() {
        let pages = ambiguous();
        let mut session = Session::from_pages(&pages);
        let default = xml(&session.score());
        assert_eq!(default, xml(&crate::sanitize(&pages)));
        session.choose(0, 0, 2).unwrap();
        assert!(session.parts[0].measures[0].reviewed);
        let chosen = xml(&session.score());
        assert_ne!(chosen, default);
        assert_eq!(
            session.choose(0, 0, 4),
            Err(ChoiceError::NoReading {
                part: 0,
                measure: 0,
                reading: 4
            })
        );
        // The empty bar.
        session.choose(0, 0, 3).unwrap();
        assert!(session.score().parts()[0].measures()[0].is_measure_rest());
        assert_eq!(
            session.choose(0, 1, 0),
            Err(ChoiceError::NoMeasure {
                part: 0,
                measure: 1
            })
        );
        assert_eq!(session.choose(1, 0, 0), Err(ChoiceError::NoPart(1)));
    }

    #[test]
    fn a_reading_written_by_hand_is_checked_and_taken() {
        let pages = ambiguous();
        let mut session = Session::from_pages(&pages);
        let default = xml(&session.score());
        let quarter = |pitches: Vec<SessionPitch>| ReadingEvent::Notes {
            marks: Vec::new(),
            duration: Fraction { num: 1, den: 4 },
            pitches,
            tied: Vec::new(),
            slash: false,
            cross: false,
        };
        let pitch = SessionPitch {
            step: StepName::E,
            alter: 0,
            octave: 4,
        };
        let mut reading = session.parts[0].measures[0].readings[0].clone();
        let invalid = |error| {
            Err(ChoiceError::Invalid {
                part: 0,
                measure: 0,
                error,
            })
        };

        // The bar is 5/4: four quarters are a quarter short, six too long.
        reading.voices[0].events = vec![quarter(vec![pitch]); 4];
        let by = Fraction { num: 1, den: 4 };
        assert_eq!(
            session.edit(0, 0, reading.clone()),
            invalid(ReadingError::Short { voice: 0, by })
        );
        reading.voices[0].events = vec![quarter(vec![pitch]); 6];
        assert_eq!(
            session.edit(0, 0, reading.clone()),
            invalid(ReadingError::Long { voice: 0, by })
        );
        reading.voices[0].events = vec![quarter(vec![pitch]); 5];
        reading.voices[0].events[2] = quarter(Vec::new());
        assert_eq!(
            session.edit(0, 0, reading.clone()),
            invalid(ReadingError::BadEvent { voice: 0, event: 2 })
        );
        assert!(!session.parts[0].measures[0].reviewed);

        // Five quarters fit, and come after the recognized readings and
        // the empty bar.
        reading.voices[0].events = vec![quarter(vec![pitch]); 5];
        let last = READINGS + 1;
        assert_eq!(session.edit(0, 0, reading.clone()), Ok(last));
        let m = &session.parts[0].measures[0];
        assert!(m.reviewed && m.reading().by_hand);
        assert_eq!(m.chosen, last);
        let edited = xml(&session.score());
        assert_ne!(edited, default);
        assert_eq!(edited.matches("<type>quarter</type>").count(), 5);

        // Writing another replaces it.
        reading.voices[0].events[4] = ReadingEvent::Rest {
            marks: Vec::new(),
            duration: Fraction { num: 1, den: 4 },
        };
        assert_eq!(session.edit(0, 0, reading), Ok(last));
        assert_eq!(session.parts[0].measures[0].readings.len(), last + 1);
        let json = serde_json::to_string(&session).unwrap();
        assert!(json.contains("\"by_hand\":true"));
        let loaded: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, session);
    }

    /// The shapes the app's window sends and expects (ui/rhythm.ts).
    #[test]
    fn readings_and_their_errors_keep_the_window_s_json_shape() {
        let json = r#"{"cost":0,"flags":[],"by_hand":true,"voices":[{"events":[
            {"kind":"notes","duration":{"num":1,"den":12},"pitches":[{"step":"E","alter":0,"octave":4}],"tied":[],"slash":false},
            {"kind":"rest","duration":{"num":1,"den":6}}],
            "tuplets":[{"first":0,"last":1,"actual":3,"normal":2}]}]}"#;
        let reading: Reading = serde_json::from_str(json).unwrap();
        assert!(reading.by_hand);
        assert_eq!(reading.voices[0].tuplets[0].actual, 3);
        let error = ReadingError::Short {
            voice: 0,
            by: Fraction { num: 1, den: 4 },
        };
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"kind":"short","voice":0,"by":{"num":1,"den":4}}"#
        );
        assert_eq!(
            serde_json::to_string(&ReadingError::Unwritable).unwrap(),
            r#"{"kind":"unwritable"}"#
        );
    }

    /// One staff of 4/4 bars, bar `i` four quarters at staff positions
    /// `bars[i]` (one per note), each read as a quarter or, dearer, an
    /// eighth.
    fn bars_of(bars: &[[i32; 4]]) -> Vec<RawPage> {
        let measures = bars
            .iter()
            .enumerate()
            .map(|(i, positions)| {
                let x0 = 100 * i as u32;
                RawMeasure {
                    clef: (i == 0).then_some(RawClef::Treble),
                    key: (i == 0).then_some(0),
                    time: (i == 0).then_some((4, 4)),
                    bounds: Some(Bounds {
                        x0,
                        y0: 20,
                        x1: x0 + 99,
                        y1: 60,
                    }),
                    events: positions
                        .iter()
                        .enumerate()
                        .map(|(j, &position)| RawEvent {
                            marks: Vec::new(),
                            kind: RawEventKind::Notes(vec![RawHead::plain(position)]),
                            durations: vec![(Rational::QUARTER, 0.0), (Rational::EIGHTH, 1.0)],
                            voice: None,
                            tuplet: None,
                            x: x0 + 10 + 20 * j as u32,
                        })
                        .collect(),
                    ..Default::default()
                }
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

    #[test]
    fn a_measure_linked_to_another_plays_what_that_one_plays() {
        let riff = [0, 2, 4, 2];
        let mut session = Session::from_pages(&bars_of(&[riff, [1, 1, 1, 1], riff, riff]));
        assert_eq!(session.lookalikes(0, 0), vec![2, 3]);
        assert!(session.lookalikes(0, 1).is_empty());

        session.link(0, 2, 0).unwrap();
        session.link(0, 3, 2).unwrap();
        let part = &session.parts[0];
        // Linked through bar 3 to bar 1, which they now follow.
        assert_eq!(part.measures[3].same_as, Some(0));
        assert_eq!((part.source(2), part.source(3)), (0, 0));
        assert!(part.measures[2].reviewed && part.measures[3].reviewed);
        assert!(session.lookalikes(0, 0).is_empty());

        // Bar 1's rhythm, fixed by hand, is theirs too.
        let mut fixed = session.parts[0].measures[0].readings[0].clone();
        let eighth = Fraction { num: 1, den: 8 };
        if let ReadingEvent::Notes { duration, .. } = &mut fixed.voices[0].events[0] {
            *duration = Fraction { num: 3, den: 8 };
        }
        if let ReadingEvent::Notes { duration, .. } = &mut fixed.voices[0].events[1] {
            *duration = eighth;
        }
        session.edit(0, 0, fixed).unwrap();
        let measures: Vec<Vec<String>> = xml(&session.score())
            .split("<measure ")
            .skip(1)
            .map(|m| {
                m.split("<note>")
                    .skip(1)
                    .map(|n| n.split("</note>").next().unwrap().to_string())
                    .collect()
            })
            .collect();
        assert_eq!(measures[0], measures[2]);
        assert_eq!(measures[0], measures[3]);
        assert_ne!(measures[0], measures[1]);

        // Unlinked, it plays its own again.
        session.unlink(0, 3).unwrap();
        assert_eq!(session.parts[0].source(3), 3);
    }

    /// `bars_of`, with each bar's notes read only as the lengths given
    /// (`None`: as `bars_of` reads them).
    fn bars_read(bars: &[([i32; 4], Lengths)]) -> Vec<RawPage> {
        let mut pages = bars_of(&bars.iter().map(|b| b.0).collect::<Vec<_>>());
        for (measure, (_, lengths)) in pages[0].systems[0].staves[0].measures.iter_mut().zip(bars) {
            if let Some(lengths) = lengths {
                for (event, &(n, d)) in measure.events.iter_mut().zip(lengths) {
                    event.durations = vec![(Rational::new(n, d), 0.0)];
                }
            }
        }
        pages
    }

    /// The lengths a bar's four notes are read as, if not the usual.
    type Lengths = Option<[(i64, i64); 4]>;

    const RIFF: [i32; 4] = [0, 2, 4, 2];
    /// Four eighths: they don't fill a 4/4 bar, so recognition is unsure.
    const SHORT: Lengths = Some([(1, 8); 4]);

    #[test]
    fn bars_that_surely_play_the_same_are_linked() {
        let pages = bars_read(&[
            (RIFF, None),
            (RIFF, None),
            ([1, 1, 1, 1], None),
            (RIFF, SHORT),
        ]);
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.flagged(), vec![(0, 3)]);
        let before = xml(&session.score());

        // Bars 2 and 4 follow bar 1: the clean reading fixes bar 4's.
        assert_eq!(session.link_lookalikes(), 2);
        let part = &session.parts[0];
        let links: Vec<_> = part
            .measures
            .iter()
            .map(|m| (m.same_as, m.auto_linked))
            .collect();
        assert_eq!(
            links,
            vec![
                (None, false),
                (Some(0), true),
                (None, false),
                (Some(0), true)
            ]
        );
        assert!(session.flagged().is_empty());
        let notes = |xml: &str, n: usize| -> String {
            let start = xml.find(&format!("<measure number=\"{n}\"")).unwrap();
            let measure = xml[start..].split("</measure>").next().unwrap();
            // Without durations, which count in the score's divisions.
            measure[measure.find("<note>").unwrap()..]
                .lines()
                .filter(|l| !l.contains("<duration>"))
                .collect()
        };
        let after = xml(&session.score());
        assert_eq!(notes(&after, 4), notes(&after, 1));
        assert_ne!(notes(&before, 4), notes(&before, 1));
        assert_eq!(notes(&after, 2), notes(&before, 2));
        // Done once, there's nothing left to link.
        assert_eq!(session.link_lookalikes(), 0);
    }

    #[test]
    fn a_bar_with_marks_of_its_own_does_not_follow_one_without() {
        let mut pages = bars_read(&[(RIFF, None), (RIFF, None), (RIFF, None), (RIFF, SHORT)]);
        let measures = &mut pages[0].systems[0].staves[0].measures;
        for i in [1, 3] {
            measures[i].events[3].marks = vec![Mark::Fall];
        }
        let mut session = Session::from_pages(&pages);
        session.link_lookalikes();
        let links: Vec<_> = session.parts[0]
            .measures
            .iter()
            .map(|m| m.same_as)
            .collect();
        assert_eq!(links, vec![None, None, Some(0), None]);
        assert_eq!(xml(&session.score()).matches("<falloff").count(), 2);
    }

    #[test]
    fn bars_read_differently_are_left_alone() {
        let other = Some([(1, 2), (1, 4), (1, 8), (1, 8)]);
        let pages = bars_read(&[(RIFF, None), (RIFF, other), (RIFF, SHORT)]);
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.link_lookalikes(), 0);
    }

    #[test]
    fn a_rhythm_read_surely_is_not_overruled_for_an_unsure_barline() {
        // Bar 3's rhythm differs, read surely; only its barline is unsure.
        let other = Some([(1, 2), (1, 4), (1, 8), (1, 8)]);
        let mut pages = bars_read(&[(RIFF, None), (RIFF, None), (RIFF, other)]);
        pages[0].systems[0].staves[0].measures[2].uncertain = true;
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.link_lookalikes(), 0);
    }

    /// The riff as a quarter-note triplet and a half note.
    const TRIPLET: Lengths = Some([(1, 6), (1, 6), (1, 6), (1, 2)]);

    #[test]
    fn a_printed_triplet_is_not_overruled_by_plain_notes() {
        let mut pages = bars_read(&[(RIFF, TRIPLET), (RIFF, None), (RIFF, None)]);
        let measure = &mut pages[0].systems[0].staves[0].measures[0];
        for event in &mut measure.events[..3] {
            event.tuplet = Some((3, 2));
        }
        let mut session = Session::from_pages(&pages);
        assert!(session.flagged().is_empty());
        assert_eq!(session.link_lookalikes(), 0);
        let tuplets = &session.parts[0].reading(0).voices[0].tuplets;
        assert_eq!(tuplets.len(), 1);
    }

    #[test]
    fn a_triplet_inferred_from_the_rhythm_follows_the_sure_readings() {
        let pages = bars_read(&[(RIFF, TRIPLET), (RIFF, None), (RIFF, None)]);
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.parts[0].reading(0).flags, [Flag::InferredTuplet]);
        assert_eq!(session.link_lookalikes(), 2);
        assert_eq!(session.parts[0].measures[0].same_as, Some(1));
    }

    #[test]
    fn bars_read_the_same_but_unsure_follow_the_first() {
        let pages = bars_read(&[(RIFF, SHORT), ([1, 1, 1, 1], None), (RIFF, SHORT)]);
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.link_lookalikes(), 1);
        assert_eq!(session.parts[0].measures[2].same_as, Some(0));
        // Unsure through bar 1, until bar 1 is checked.
        assert_eq!(session.flagged(), vec![(0, 0), (0, 2)]);
        session.choose(0, 0, 0).unwrap();
        assert!(session.flagged().is_empty());
    }

    #[test]
    fn a_bar_unlinked_stays_apart() {
        let pages = bars_read(&[(RIFF, None), (RIFF, None), (RIFF, SHORT)]);
        let mut session = Session::from_pages(&pages);
        assert_eq!(session.link_lookalikes(), 2);
        session.unlink(0, 2).unwrap();
        assert_eq!(session.link_lookalikes(), 0);
        assert_eq!(session.flagged(), vec![(0, 2)]);

        // Also once the session is built again (after a bar correction).
        let mut again = Session::from_pages(&pages);
        again.keep_choices(&session);
        assert_eq!(again.link_lookalikes(), 1);
        assert_eq!(again.parts[0].measures[2].same_as, None);
    }

    #[test]
    fn some_links_cant_be_made() {
        let mut pages = bars_of(&[[0, 2, 4, 2], [0, 2, 4, 2], [0, 2, 4, 2]]);
        pages[0].systems[0].staves[0].measures[2].time = Some((3, 4));
        let mut session = Session::from_pages(&pages);
        let reason = |r: Result<(), ChoiceError>| match r {
            Err(ChoiceError::Unlinkable { reason, .. }) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(session.link(0, 2, 0)), "they aren't as long");
        session.link(0, 1, 0).unwrap();
        assert_eq!(
            reason(session.link(0, 0, 1)),
            "that one is the same as this one"
        );
        assert_eq!(
            reason(session.link(0, 0, 0)),
            "that one is the same as this one"
        );
        assert_eq!(
            session.link(0, 5, 0),
            Err(ChoiceError::NoMeasure {
                part: 0,
                measure: 5
            })
        );

        // A link loaded from a file that goes nowhere is no link.
        session.parts[0].measures[0].same_as = Some(9);
        assert_eq!(session.parts[0].source(0), 0);
        xml(&session.score());
    }

    #[test]
    fn why_a_measure_is_flagged_is_kept_apart() {
        let session = Session::from_pages(&[RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![
                    RawStaff {
                        measures: vec![RawMeasure {
                            uncertain: true,
                            ..Default::default()
                        }],
                    },
                    RawStaff::default(),
                ],
                parts: Vec::new(),
            }],
        }]);
        assert_eq!(
            session.parts[0].measures[0].flags,
            vec![Flag::UncertainBarline, Flag::UnreadClef]
        );
        assert_eq!(
            session.parts[1].measures[0].flags,
            vec![Flag::MissingMeasure]
        );
        assert_eq!(session.flagged(), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn a_hand_edited_reading_that_does_not_add_up_becomes_a_rest() {
        let mut session = Session::from_pages(&ambiguous());
        if let ReadingEvent::Notes { duration, .. } =
            &mut session.parts[0].measures[0].readings[0].voices[0].events[0]
        {
            *duration = Fraction { num: 1, den: 0 };
        }
        let score = session.score();
        assert!(score.parts()[0].measures()[0].is_measure_rest());
        xml(&score);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(300))]

        /// The session's defaults are the sanitizer as it was (which
        /// didn't know repeat signs).
        #[test]
        fn default_choices_give_what_sanitize_gave(pages in prop::collection::vec(arb_page(), 0..3)) {
            let repeats = pages.iter().flat_map(|p| &p.systems).flat_map(|s| &s.staves).flat_map(|s| &s.measures).any(|m| m.repeat.is_some() || !m.chords.is_empty() || !m.markings.is_empty() || m.structure != crate::RawStructure::default());
            prop_assume!(!repeats);
            let session = Session::from_pages(&pages);
            prop_assert_eq!(xml(&session.score()), xml(&crate::legacy::sanitize(&pages)));
        }

        /// Whatever is chosen, the score verifies and keeps its shape, and
        /// the session survives a trip through JSON.
        #[test]
        fn any_choice_verifies(
            pages in prop::collection::vec(arb_page(), 0..3),
            picks in prop::collection::vec(0usize..READINGS, 64),
        ) {
            let mut session = Session::from_pages(&pages);
            let default_count = session.score().measure_count();
            session.link_lookalikes();
            let mut i = 0;
            for p in 0..session.parts.len() {
                for m in 0..session.parts[p].measures.len() {
                    let n = session.parts[p].measures[m].readings.len();
                    // The recognized readings and an empty bar.
                    prop_assert!((1..=READINGS + 1).contains(&n));
                    let _ = session.choose(p, m, picks[i % picks.len()] % n);
                    // And some play the same as another measure.
                    if picks[(i + 1) % picks.len()] == 0 {
                        let to = picks[(i + 2) % picks.len()] * 7 % session.parts[p].measures.len();
                        let _ = session.link(p, m, to);
                    }
                    i += 1;
                }
            }
            let json = serde_json::to_string(&session).unwrap();
            let loaded: Session = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(&loaded, &session);
            let score = loaded.score();
            prop_assert_eq!(score.measure_count(), default_count);
            prop_assert_eq!(xml(&score), xml(&session.score()));
        }
    }
}
