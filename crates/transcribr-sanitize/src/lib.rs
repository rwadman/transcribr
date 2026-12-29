//! Raw recognition output → IR (PLAN.md §2, layer 2). Recognition is
//! uncertain, so everything here is a total function: it may produce
//! wrong music, but never an invalid score. Anything it had to repair is
//! flagged, so the user can see where to look.

#[cfg(test)]
extern crate self as transcribr_sanitize;

#[cfg(test)]
#[path = "../tests/arb/mod.rs"]
mod arb;
mod chords;
#[cfg(test)]
mod legacy;
mod markings;
mod music;
mod session;
mod structure;

pub use chords::parse as parse_chord;
pub use markings::{BarMarkings, Marking, MarkingKind};
pub use music::{
    lengths_like_plain, measure_readings, measure_voices, pitch_at, solve, solve_k, MeasureVoices,
    RawEvent, RawEventKind, RawHead, Ties,
};
pub use session::{
    Attributes, Bounds, Choice, ChoiceError, Flag, Fraction, Location, Reading, ReadingError,
    ReadingEvent, ReadingVoice, Session, SessionClef, SessionMeasure, SessionPart, SessionPitch,
    SignName, StepName, TupletSpan, READINGS,
};
pub use structure::{Bar, Player, Reread, RereadLine, Structure, SystemBars};

pub use transcribr_ir::AfterSyllable;

use markings::Slur;
use transcribr_ir::{
    Clef, ClefSign, Event, Heading, Measure, Pitch, Rational, Score, SpanRegistry, Time,
};

/// Everything recognized on one page, top to bottom. Like the review
/// session, it is plain data (serde), so that work saved half done can
/// still have its bars corrected later.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RawPage {
    pub systems: Vec<RawSystem>,
    /// The titles, credits and part name printed over its music.
    #[serde(default, skip_serializing_if = "Heading::is_empty")]
    pub heading: Heading,
}

/// One line of music: the staves that are played together, top to
/// bottom.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RawSystem {
    pub staves: Vec<RawStaff>,
    /// The part each staff belongs to, where that's known: who plays can
    /// change through a piece (a soloist, then a choir), and a part with
    /// no staff here rests. Empty, or not one part for each staff: staff
    /// `i` belongs to part `i`, and a part without one is missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<usize>,
}

/// More parts than any score has: numbers past it are damage.
const MOST_PARTS: usize = 512;

/// `parts` if it names a part for each of `staves` staves, all different.
pub(crate) fn known_parts(parts: &[usize], staves: usize) -> Option<&[usize]> {
    let distinct = |(i, p): (usize, &usize)| *p < MOST_PARTS && !parts[..i].contains(p);
    (staves > 0 && parts.len() == staves && parts.iter().enumerate().all(distinct)).then_some(parts)
}

impl RawSystem {
    /// The part of staff `staff`.
    pub fn part_of(&self, staff: usize) -> usize {
        known_parts(&self.parts, self.staves.len()).map_or(staff, |p| p[staff])
    }

    /// The staff of part `part`, if it has one here.
    pub fn staff_of(&self, part: usize) -> Option<&RawStaff> {
        match known_parts(&self.parts, self.staves.len()) {
            Some(parts) => self.staves.get(parts.iter().position(|&p| p == part)?),
            None => self.staves.get(part),
        }
    }

    /// Whether part `part` is known to have no staff here, so it rests.
    pub fn leaves_out(&self, part: usize) -> bool {
        known_parts(&self.parts, self.staves.len()).is_some_and(|p| !p.contains(&part))
    }

    /// How many parts there must be for this system's staves.
    pub fn part_count(&self) -> usize {
        match known_parts(&self.parts, self.staves.len()) {
            Some(parts) => parts.iter().max().map_or(0, |p| p + 1),
            None => self.staves.len(),
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RawStaff {
    pub measures: Vec<RawMeasure>,
}

/// What [`transcribr_ir::Structure`] says, as read off the page (and
/// kept in the review session).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RawStructure {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeat_start: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeat_end: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub double_bar: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub final_bar: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending_stop: Option<(String, bool)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub segno: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coda: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jumps: Vec<String>,
}

impl RawStructure {
    /// The parts that belong at the measure's start (its left barline,
    /// segno and coda) and at its end (the rest), for a multi-bar rest
    /// written as several measures.
    pub fn split(&self) -> (transcribr_ir::Structure, transcribr_ir::Structure) {
        let start = transcribr_ir::Structure {
            repeat_start: self.repeat_start,
            ending_start: self.ending_start.clone(),
            segno: self.segno,
            coda: self.coda,
            ..Default::default()
        };
        let end = transcribr_ir::Structure {
            repeat_end: self.repeat_end,
            right_bar: if self.final_bar {
                transcribr_ir::BarStyle::Final
            } else if self.double_bar {
                transcribr_ir::BarStyle::Double
            } else {
                transcribr_ir::BarStyle::Regular
            },
            ending_stop: self.ending_stop.clone(),
            jumps: self.jumps.clone(),
            ..Default::default()
        };
        (start, end)
    }

    /// All of it on one measure.
    pub fn to_structure(&self) -> transcribr_ir::Structure {
        let (start, end) = self.split();
        transcribr_ir::Structure {
            repeat_start: start.repeat_start,
            ending_start: start.ending_start,
            segno: start.segno,
            coda: start.coda,
            ..end
        }
    }
}

/// A dynamic, hairpin end, rehearsal mark, tempo mark or text printed at
/// a measure, placed like a [`RawChord`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RawMarking {
    pub kind: RawMarkingKind,
    pub before: usize,
    pub before_upper: usize,
    pub at: f64,
    /// For a hairpin's end, how far it is printed from the event before it
    /// to the next one, or to the end of the measure ([`past`]). Sessions
    /// saved without it have them at the next one.
    #[serde(default = "at_next")]
    pub past: f64,
    /// Where someone put it, from the start of the measure, whatever
    /// notes it was printed at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Fraction>,
    #[serde(default)]
    pub below: bool,
    /// Whether it belongs to the notes of voice 2, as lyrics can, and is
    /// placed among them: it is after `before` less `before_upper` of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lower: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawMarkingKind {
    Dynamic(String),
    WedgeStart {
        crescendo: bool,
    },
    WedgeStop,
    /// A slur over the notes of a voice (counting from 0), from the note
    /// it's at to the one its stop is at.
    SlurStart {
        voice: usize,
    },
    SlurStop {
        voice: usize,
    },
    Rehearsal(String),
    /// Beats a minute of a note value (`beat_den`: 4 for quarters).
    Tempo {
        beat_den: u32,
        dotted: bool,
        per_minute: u32,
    },
    Words(String),
    /// A syllable sung on the note it's at, in a verse (counting from 1).
    Lyric {
        verse: u8,
        text: String,
        #[serde(default)]
        then: AfterSyllable,
    },
}

fn at_next() -> f64 {
    1.0
}

impl RawMarkingKind {
    /// How much room is left between it and what it reaches, in staff
    /// spaces: a hairpin is drawn to end a little before the next note or
    /// the barline.
    pub fn gap(&self) -> f64 {
        match self {
            RawMarkingKind::WedgeStop => 1.0,
            _ => 0.0,
        }
    }
}

/// How far column `x` is from the event before it to the one after it
/// (their centres; `sp` is the staff space), or to the measure's `end`:
/// 0 to 1. Before the first event, 0.
pub fn past(x: f64, before: Option<f64>, after: Option<f64>, end: f64, sp: f64) -> f64 {
    // From where their heads start.
    let left = |centre: f64| centre - 0.6 * sp;
    let Some(from) = before.map(left) else {
        return 0.0;
    };
    let to = after.map_or(end, left);
    ((x - from) / (to - from).max(1.0)).clamp(0.0, 1.0)
}

/// A chord symbol over a measure, as printed, and where it is: how many
/// of the measure's events (in the order given, left to right) come
/// before it, counting all of them and only those not in voice 2, and
/// how far across the measure it is (0 to 1), for a measure read as a
/// rest.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RawChord {
    pub text: String,
    pub before: usize,
    pub before_upper: usize,
    pub at: f64,
    /// Where someone put it, from the start of the measure, whatever
    /// notes it was printed at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Fraction>,
}

/// One measure as seen on the page. A multi-bar rest is one measure on
/// the page but `count` measures in the score. Clef, key and time are
/// what was read at the start of the measure (`None`: nothing shown, or
/// nothing readable).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RawMeasure {
    /// Dynamics, hairpins, rehearsal and tempo marks, text.
    pub markings: Vec<RawMarking>,
    /// Repeats, ending, barline and jumps at this measure.
    pub structure: RawStructure,
    /// Chord symbols printed over the measure.
    pub chords: Vec<RawChord>,
    /// A repeat sign (simile): the measure is the `n` measures before
    /// it played again.
    pub repeat: Option<u8>,
    pub multi_rest: Option<u32>,
    /// The recognizer wasn't sure of the barlines bounding this measure.
    pub uncertain: bool,
    /// The recognizer wasn't sure of the multi-bar rest's count.
    pub count_uncertain: bool,
    /// Recognition didn't read it at all: it's in a line it missed,
    /// drawn in by hand.
    pub unread: bool,
    /// Where the measure is on its page, if known.
    pub bounds: Option<Bounds>,
    pub clef: Option<RawClef>,
    /// Sharps (positive) or flats (negative).
    pub key: Option<i8>,
    /// Beats and beat type, unvalidated.
    pub time: Option<(u32, u32)>,
    /// The measure's notes and rests in order; none means a measure rest.
    pub events: Vec<RawEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawClef {
    Treble,
    Treble8vb,
    Bass,
    Bass8vb,
    Percussion,
}

impl RawClef {
    pub fn to_clef(self) -> Clef {
        match self {
            RawClef::Treble => Clef::treble(),
            RawClef::Treble8vb => Clef::new(ClefSign::G, 2, -1).expect("treble 8vb is valid"),
            RawClef::Bass => Clef::bass(),
            RawClef::Bass8vb => Clef::new(ClefSign::F, 4, -1).expect("bass 8vb is valid"),
            RawClef::Percussion => Clef::percussion(),
        }
    }
}

/// Builds a score from recognized pages. Repairs, each flagged:
/// - a system with fewer staves than the score has parts gets measure
///   rests for the missing parts (not flagged where it's known which
///   parts its staves are: the others rest);
/// - a staff with fewer measures than the longest staff in its system is
///   padded with measure rests;
/// - a multi-bar rest whose count is 0 or 1, or that other staves of its
///   system don't share, becomes plain measure rests;
/// - staves of a system that disagree on a time signature get the most
///   common reading; one that can't be represented is ignored;
/// - a system start where no clef was read keeps the previous clef and
///   key, and a score with no readable time signature is in 4/4.
///
/// This is a [`Session`] with every default choice taken.
pub fn sanitize(pages: &[RawPage]) -> Score {
    Session::from_pages(pages).score()
}

/// The time signature most staves read here, and whether any staff read
/// something else (a different or unrepresentable signature).
pub(crate) fn consensus_time(raws: &[Option<&RawMeasure>]) -> (Option<Time>, bool) {
    let readings: Vec<Option<Time>> = raws
        .iter()
        .flatten()
        .filter_map(|r| r.time)
        .map(|(beats, beat_type)| {
            let beats = u8::try_from(beats).ok()?;
            let beat_type = u8::try_from(beat_type).ok()?;
            Time::new(beats, beat_type).ok()
        })
        .collect();
    let valid: Vec<Time> = readings.iter().flatten().copied().collect();
    let best = valid
        .iter()
        .max_by_key(|t| valid.iter().filter(|o| o == t).count())
        .copied();
    let disputed = readings.iter().any(|t| *t != best);
    (best, disputed)
}

/// Puts `slur` over the notes of its voice: from the first one where it
/// starts or after to the last one where it ends or before. Over fewer than two notes there is none.
pub(crate) fn link_slur(
    measures: &mut [Measure],
    Slur { voice, from, to }: Slur,
    registry: &mut SpanRegistry,
) {
    let mut ends: Option<((usize, usize), (usize, usize))> = None;
    for (m, measure) in measures.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let Some(v) = measure.voices().get(voice) else {
            continue;
        };
        let mut at = Rational::ZERO;
        for (e, event) in v.events().iter().enumerate() {
            let end = at + event.duration();
            // A note still sounding there counts as there.
            let within = (m, end) > from && (m, at) <= to;
            if within && matches!(event, Event::Chord { .. }) {
                ends = Some((ends.map_or((m, e), |(first, _)| first), (m, e)));
            }
            at = end;
        }
    }
    let Some((first, last)) = ends.filter(|(first, last)| first != last) else {
        return;
    };
    let id = registry.open();
    let mut slurs = |(m, e): (usize, usize), start: bool| {
        let ends = measures[m].voice_mut(voice).and_then(|v| v.slurs_mut(e));
        if let Some((starts, stops)) = ends {
            if start { starts } else { stops }.push(id);
        }
    };
    slurs(first, true);
    slurs(last, false);
    let _ = registry.close(id);
}

pub(crate) fn four_four() -> Time {
    Time::new(4, 4).expect("4/4 is a valid time signature")
}

/// How many measures it takes to tell the time by.
const ENOUGH_MEASURES: usize = 8;

/// The time of `systems` where no signature was read in any of them: the
/// one the measures' rhythms fit clearly better than 4/4, if there is one. Taken for 4/4, a waltz would have every
/// measure stretched.
pub(crate) fn time_by_rhythm(systems: &[&RawSystem]) -> Option<Time> {
    /// A measure that can't be made to fit costs as much as one that
    /// takes some misreading.
    const UNFIT: f64 = 4.0;
    /// How much better than 4/4 a time has to fit, a measure.
    const CLEARLY: f64 = 1.0;
    let measures: Vec<&RawMeasure> = systems
        .iter()
        .flat_map(|s| &s.staves)
        .flat_map(|s| &s.measures)
        .collect();
    let unread = measures.iter().all(|m| m.time.is_none());
    let measures: Vec<&RawMeasure> = measures
        .into_iter()
        .filter(|m| {
            let rest = |e: &RawEvent| e.kind == RawEventKind::MeasureRest;
            !m.events.is_empty()
                && m.multi_rest.is_none()
                && m.repeat.is_none()
                && !m.events.iter().any(|e| rest(e) || e.voice == Some(2))
        })
        .collect();
    if !unread || measures.len() < ENOUGH_MEASURES {
        return None;
    }
    let cost = |time: Time| -> f64 {
        let length = time.measure_length();
        let costs = measures.iter().map(|m| {
            let best = solve_k(&m.events, length, 1);
            best.first().map_or(UNFIT, |b| b.1.min(UNFIT))
        });
        costs.sum::<f64>() / measures.len() as f64
    };
    let common = cost(four_four());
    [(3, 4), (2, 4), (6, 8)]
        .into_iter()
        .filter_map(|(b, t)| Time::new(b, t).ok())
        .map(|time| (time, cost(time)))
        .filter(|(_, cost)| *cost < common - CLEARLY)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(time, _)| time)
}

/// Ties each note read as tied to the next note of its voice, where that
/// note has the same step and octave: within a measure, or into the
/// first event of the next measure (the same voice, else the first). A
/// tie into the next measure carries the note's accidental with it. A
/// tie with no such note to land on is dropped.
pub(crate) fn link_ties(measures: &mut [Measure], ties: &[Vec<Ties>], registry: &mut SpanRegistry) {
    for m in 0..measures.len() {
        for (v, voice_ties) in ties.get(m).into_iter().flatten().enumerate() {
            for (e, pitches) in voice_ties.iter().enumerate() {
                let within = e + 1 < measures[m].voices()[v].events().len();
                let (tm, tv, te) = if within {
                    (m, v, e + 1)
                } else if m + 1 < measures.len() {
                    let next = measures[m + 1].voices().len();
                    (m + 1, if v < next { v } else { 0 }, 0)
                } else {
                    continue;
                };
                let same_note =
                    |a: Pitch, b: Pitch| a.step() == b.step() && a.octave() == b.octave();
                for &read in pitches {
                    // The head as it is now: a tie into it may have
                    // carried an accidental in.
                    let Some((s, pitch)) = measures[m]
                        .voice_mut(v)
                        .and_then(|voice| voice.heads_mut(e))
                        .and_then(|heads| {
                            heads
                                .iter()
                                .position(|h| same_note(h.pitch, read) && h.tie_start.is_none())
                                .map(|s| (s, heads[s].pitch))
                        })
                    else {
                        continue;
                    };
                    let Some(target) = measures[tm].voice_mut(tv).and_then(|t| t.heads_mut(te))
                    else {
                        break;
                    };
                    let Some(k) = target
                        .iter()
                        .position(|h| same_note(h.pitch, pitch) && h.tie_stop.is_none())
                    else {
                        continue;
                    };
                    // Carrying the accidental mustn't make it a copy of
                    // another head in the chord.
                    if target
                        .iter()
                        .enumerate()
                        .any(|(j, h)| j != k && h.pitch == pitch)
                    {
                        continue;
                    }
                    let id = registry.open();
                    target[k].pitch = pitch;
                    target[k].tie_stop = Some(id);
                    if let Some(source) = measures[m].voice_mut(v).and_then(|x| x.heads_mut(e)) {
                        source[s].tie_start = Some(id);
                    }
                    let _ = registry.close(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::Rational;

    fn plain(multi_rest: Option<u32>) -> RawMeasure {
        RawMeasure {
            multi_rest,
            ..Default::default()
        }
    }

    fn staff(measures: &[Option<u32>]) -> RawStaff {
        RawStaff {
            measures: measures.iter().map(|&m| plain(m)).collect(),
        }
    }

    fn headed(clef: RawClef, key: i8, time: Option<(u32, u32)>) -> RawMeasure {
        RawMeasure {
            clef: Some(clef),
            key: Some(key),
            time,
            ..Default::default()
        }
    }

    #[test]
    fn single_staff_systems_concatenate_into_one_part() {
        let page = RawPage {
            heading: Default::default(),
            systems: vec![
                RawSystem {
                    staves: vec![staff(&[None, None, None])],
                    parts: Vec::new(),
                },
                RawSystem {
                    staves: vec![staff(&[None, Some(8), None])],
                    parts: Vec::new(),
                },
            ],
        };
        let score = sanitize(&[page]);
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.measure_count(), 3 + 1 + 8 + 1);
        let measures = score.parts()[0].measures();
        assert!(measures[3].new_system());
        assert_eq!(measures[4].multi_rest(), Some(8));
    }

    #[test]
    fn an_unread_time_is_told_by_the_rhythm() {
        let bars = |quarters: usize, count: usize| {
            let quarter = |i| RawEvent {
                marks: Vec::new(),
                kind: RawEventKind::Notes(vec![RawHead::plain(i as i32)]),
                durations: vec![(Rational::QUARTER, 0.0), (Rational::HALF, 3.0)],
                voice: None,
                tuplet: None,
                x: 100 * i as u32,
            };
            let measure = RawMeasure {
                events: (0..quarters).map(quarter).collect(),
                ..Default::default()
            };
            RawSystem {
                staves: vec![RawStaff {
                    measures: vec![measure; count],
                }],
                parts: Vec::new(),
            }
        };
        assert_eq!(time_by_rhythm(&[&bars(3, 8)]), Time::new(3, 4).ok());
        assert_eq!(time_by_rhythm(&[&bars(4, 8)]), None);
        // Too few to tell.
        assert_eq!(time_by_rhythm(&[&bars(3, 4)]), None);
    }

    #[test]
    fn short_staff_is_padded_and_flagged() {
        let page = RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![staff(&[None, None, None]), staff(&[None])],
                parts: Vec::new(),
            }],
        };
        let score = sanitize(&[page]);
        assert_eq!(score.parts().len(), 2);
        let second = score.parts()[1].measures();
        assert_eq!(second.len(), 3);
        assert!(second[1].flagged() && second[2].flagged());
    }

    #[test]
    fn nothing_recognized_still_gives_a_score() {
        let score = sanitize(&[]);
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.measure_count(), 1);
        assert!(score.parts()[0].measures()[0].flagged());
    }

    #[test]
    fn signatures_set_measure_lengths_and_carry_over() {
        let system = |first: RawMeasure| RawSystem {
            staves: vec![RawStaff {
                measures: vec![
                    first,
                    plain(None),
                    RawMeasure {
                        time: Some((3, 4)),
                        ..plain(None)
                    },
                ],
            }],
            parts: Vec::new(),
        };
        let page = RawPage {
            heading: Default::default(),
            systems: vec![
                system(headed(RawClef::Bass, -3, Some((6, 8)))),
                system(headed(RawClef::Bass, -3, None)),
            ],
        };
        let score = sanitize(&[page]);
        let measures = score.parts()[0].measures();
        let first = measures[0].attributes();
        assert_eq!(first.clef, Some(Clef::bass()));
        assert_eq!(first.key.map(|k| k.fifths()), Some(-3));
        assert_eq!(first.time, Some(Time::new(6, 8).unwrap()));
        assert_eq!(measures[1].length(), Rational::new(3, 4));
        assert_eq!(
            measures[2].attributes().time,
            Some(Time::new(3, 4).unwrap())
        );
        assert_eq!(measures[2].length(), Rational::new(3, 4));
        // The second system repeats clef and key: no new attributes.
        assert!(measures[3].attributes().clef.is_none());
        assert!(measures[3].attributes().key.is_none());
        assert_eq!(measures[3].length(), Rational::new(3, 4));
    }

    #[test]
    fn notes_before_the_first_readable_clef_use_that_clef() {
        let note = RawMeasure {
            events: vec![RawEvent {
                marks: Vec::new(),
                kind: RawEventKind::Notes(vec![RawHead::plain(0)]),
                durations: vec![(transcribr_ir::Rational::WHOLE, 0.0)],
                voice: None,
                tuplet: None,
                x: 0,
            }],
            ..Default::default()
        };
        let page = RawPage {
            heading: Default::default(),
            systems: vec![
                RawSystem {
                    staves: vec![RawStaff {
                        measures: vec![note.clone()],
                    }],
                    parts: Vec::new(),
                },
                RawSystem {
                    staves: vec![RawStaff {
                        measures: vec![RawMeasure {
                            clef: Some(RawClef::Bass),
                            ..note
                        }],
                    }],
                    parts: Vec::new(),
                },
            ],
        };
        let score = sanitize(&[page]);
        let first = &score.parts()[0].measures()[0];
        assert_eq!(first.attributes().clef, Some(Clef::bass()));
        match &first.voices()[0].events()[0] {
            transcribr_ir::Event::Chord { notes, .. } => {
                // The bottom line of the bass staff is G2.
                assert_eq!(notes[0].pitch.octave(), 2);
            }
            other => panic!("expected a note, got {other:?}"),
        }
    }

    #[test]
    fn disputed_time_takes_the_majority_and_flags() {
        let staff = |time| RawStaff {
            measures: vec![headed(RawClef::Treble, 0, Some(time))],
        };
        let page = RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![staff((3, 4)), staff((3, 4)), staff((2, 4))],
                parts: Vec::new(),
            }],
        };
        let score = sanitize(&[page]);
        for part in score.parts() {
            assert_eq!(
                part.measures()[0].attributes().time,
                Some(Time::new(3, 4).unwrap())
            );
            assert!(part.measures()[0].flagged());
        }
    }

    #[test]
    fn unrepresentable_time_is_ignored_and_flagged() {
        let page = RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![headed(RawClef::Treble, 0, Some((12, 20)))],
                }],
                parts: Vec::new(),
            }],
        };
        let score = sanitize(&[page]);
        let first = &score.parts()[0].measures()[0];
        assert_eq!(first.attributes().time, Some(Time::new(4, 4).unwrap()));
        assert!(first.flagged());
    }

    #[test]
    fn a_tie_across_the_barline_carries_its_accidental() {
        let note = |accidental, tied| RawEvent {
            marks: Vec::new(),
            kind: RawEventKind::Notes(vec![RawHead {
                position: 1,
                accidental,
                tied,
                slash: false,
                cross: false,
            }]),
            durations: vec![(transcribr_ir::Rational::WHOLE, 0.0)],
            voice: None,
            tuplet: None,
            x: 0,
        };
        // F#4 tied over two barlines to F4 heads drawn without a sharp.
        let measures = vec![
            RawMeasure {
                events: vec![note(Some(1), true)],
                ..Default::default()
            },
            RawMeasure {
                events: vec![note(None, true)],
                ..Default::default()
            },
            RawMeasure {
                events: vec![note(None, false)],
                ..Default::default()
            },
        ];
        let page = RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
                parts: Vec::new(),
            }],
        };
        let score = sanitize(&[page]);
        let head = |m: usize| match &score.parts()[0].measures()[m].voices()[0].events()[0] {
            transcribr_ir::Event::Chord { notes, .. } => notes[0].clone(),
            other => panic!("expected a note, got {other:?}"),
        };
        assert!(head(0).tie_start.is_some());
        assert_eq!(head(1).pitch.alter(), 1);
        assert!(head(1).tie_stop.is_some() && head(1).tie_start.is_some());
        // Each tie lands on F4 by step and octave and carries the sharp.
        assert_eq!(head(2).pitch.alter(), 1);
        assert!(head(2).tie_stop.is_some() && head(2).tie_start.is_none());
        let xml = transcribr_musicxml::write_verified(&score);
        assert!(!xml.fell_back_to_skeleton);
        assert_eq!(xml.musicxml.matches(r#"<tie type="start"/>"#).count(), 2);
    }

    #[test]
    fn a_repeat_sign_plays_the_measure_before_again() {
        let quarters = || RawMeasure {
            events: (0..4)
                .map(|i| RawEvent {
                    marks: Vec::new(),
                    kind: RawEventKind::Notes(vec![RawHead::plain(i)]),
                    durations: vec![(transcribr_ir::Rational::QUARTER, 0.0)],
                    voice: None,
                    tuplet: None,
                    x: 0,
                })
                .collect(),
            ..Default::default()
        };
        let page = RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![
                        quarters(),
                        RawMeasure {
                            repeat: Some(1),
                            ..Default::default()
                        },
                    ],
                }],
                parts: Vec::new(),
            }],
        };
        let score = sanitize(&[page]);
        let measures = score.parts()[0].measures();
        assert_eq!(measures[1].voices()[0].events().len(), 4);
        assert!(!measures[1].flagged());
    }
}
