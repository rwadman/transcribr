//! Notes and rests within a measure: pitches from staff positions, and
//! durations chosen so the measure adds up (PLAN.md §3, "Rhythm: solve
//! it, don't count it").

use std::collections::HashMap;

use transcribr_ir::{Clef, ClefSign, Event, Key, NoteHead, Pitch, Rational, Step, Tuplet, Voice};

/// One thing in a measure's voice, as recognized: what it is, and the
/// durations it could have, each with a cost (lower is likelier).
#[derive(Clone, Debug)]
pub struct RawEvent {
    pub kind: RawEventKind,
    pub durations: Vec<(Rational, f64)>,
    /// The tuplet (actual, normal) of a printed number this event sits
    /// under (5:4 under a "5"). Its durations that aren't plain note
    /// values are in that ratio; without a number, they are triplets.
    pub tuplet: Option<(u8, u8)>,
    /// The voice it seems to belong to where the staff has two at once
    /// (1 stems up or a rest raised, 2 stems down or a rest lowered);
    /// `None` when there's no telling, or only one voice.
    pub voice: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RawEventKind {
    /// Noteheads sounding together.
    Notes(Vec<RawHead>),
    Rest,
    /// A whole rest: the whole measure, whatever its length.
    MeasureRest,
}

/// A notehead: its staff position (half staff spaces above the bottom
/// line) and the accidental drawn before it, if any (-1 flat, 0
/// natural, 1 sharp, ±2 double).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawHead {
    pub position: i32,
    pub accidental: Option<i8>,
    /// Tied to the next note at this position.
    pub tied: bool,
}

impl RawHead {
    pub fn plain(position: i32) -> RawHead {
        RawHead {
            position,
            accidental: None,
            tied: false,
        }
    }
}

/// Picks one duration per event so that they add up to exactly
/// `length`, at the lowest total cost. `None` if no combination does.
///
/// A duration that isn't a plain note value (a power-of-two denominator)
/// is a tuplet value: in the ratio of the number the event sits under, or
/// else a triplet (two thirds of a written note value). Tuplets must come
/// in complete groups — `n` written values of one note value for an
/// `n`-tuplet (3/8 for three triplet eighths) — so the search tracks the
/// ratio and written length of an open group and only finishes with none
/// open.
pub fn solve(events: &[RawEvent], length: Rational) -> Option<Vec<Rational>> {
    solve_up_to(events, length, true)
}

/// The longest total of at most `length` the events can add up to (no
/// triplet group left open), for a voice that is only partly written.
fn longest_fill(events: &[RawEvent], length: Rational) -> Option<Rational> {
    let durations = solve_up_to(events, length, false)?;
    Some(durations.into_iter().fold(Rational::ZERO, |a, d| a + d))
}

/// [`solve`], or with `exact` false, the cheapest of the longest totals
/// up to `length`.
fn solve_up_to(events: &[RawEvent], length: Rational, exact: bool) -> Option<Vec<Rational>> {
    if events.len() == 1 && events[0].kind == RawEventKind::MeasureRest {
        return Some(vec![length]);
    }
    type State = (Rational, Open);
    // For each event, reachable (total, open triplet) states -> (cost,
    // chosen duration, previous state).
    let mut layers: Vec<HashMap<State, (f64, Rational, State)>> = Vec::new();
    let start: State = (Rational::ZERO, CLOSED);
    let mut reachable: HashMap<State, f64> = HashMap::from([(start, 0.0)]);
    for event in events {
        let options: Vec<(Rational, f64)> = match event.kind {
            RawEventKind::MeasureRest => vec![(Rational::WHOLE, 0.0)],
            _ => event.durations.clone(),
        };
        let mut next: HashMap<State, (f64, Rational, State)> = HashMap::new();
        for (&previous, &cost) in &reachable {
            let (total, open) = previous;
            for &(duration, extra) in &options {
                let sum = total + duration;
                let ratio = ratio_of(event, duration);
                let Some(open_after) = advance_group(open, ratio, duration) else {
                    continue;
                };
                if sum > length {
                    continue;
                }
                let state = (sum, open_after);
                let candidate = (cost + extra, duration, previous);
                if next.get(&state).is_none_or(|&(c, _, _)| candidate.0 < c) {
                    next.insert(state, candidate);
                }
            }
        }
        reachable = next.iter().map(|(&state, &(c, _, _))| (state, c)).collect();
        layers.push(next);
    }
    let mut state: State = if exact {
        (length, CLOSED)
    } else {
        reachable
            .iter()
            .filter(|((_, open), _)| *open == CLOSED)
            .max_by(|(a, ca), (b, cb)| a.0.cmp(&b.0).then(cb.total_cmp(ca)))
            .map(|(&state, _)| state)?
    };
    let mut chosen = Vec::with_capacity(events.len());
    for layer in layers.iter().rev() {
        let &(_, duration, previous) = layer.get(&state)?;
        chosen.push(duration);
        state = previous;
    }
    chosen.reverse();
    Some(chosen)
}

/// An open tuplet group: its ratio (actual, normal), written length so
/// far, and shortest written value.
type Open = (u8, u8, Rational, Rational);
const CLOSED: Open = (0, 0, Rational::ZERO, Rational::ZERO);

/// A plain note value: a power of two, or dotted ones (their
/// denominators are powers of two too).
fn is_plain(duration: Rational) -> bool {
    let den = duration.den();
    den > 0 && den & (den - 1) == 0
}

/// The tuplet ratio `duration` would be in for `event`: none for a plain
/// value.
fn ratio_of(event: &RawEvent, duration: Rational) -> Option<(u8, u8)> {
    let printed = event.tuplet.filter(|&(n, m)| n > 0 && m > 0);
    (!is_plain(duration)).then(|| printed.unwrap_or((3, 2)))
}

/// The written value of a sounding `duration` in `ratio`.
fn written(ratio: Option<(u8, u8)>, duration: Rational) -> Rational {
    match ratio {
        Some((n, m)) => duration.scaled(n as i64, m as i64),
        None => duration,
    }
}

/// The open group after `duration` (in `ratio`): `None` if this breaks a
/// group (a plain value or another ratio while one is open, or a group
/// that can no longer close).
fn advance_group(open: Open, ratio: Option<(u8, u8)>, duration: Rational) -> Option<Open> {
    let Some((n, m)) = ratio else {
        return (open == CLOSED).then_some(CLOSED);
    };
    if open != CLOSED && (open.0, open.1) != (n, m) {
        return None;
    }
    let value = written(ratio, duration);
    let total = open.2 + value;
    let shortest = if open == CLOSED {
        value
    } else {
        open.3.min(value)
    };
    if closes(total, n, shortest) {
        Some(CLOSED)
    } else if total < Rational::new(n as i64, 2) {
        Some((n, m, total, shortest))
    } else {
        None
    }
}

/// Whether `written` is `n` of one note value, a half down to a 32nd, and
/// none shorter than the group's `shortest` (three sixteenths are half a
/// sextuplet of sixteenths, not a whole one of 32nds).
fn closes(written: Rational, n: u8, shortest: Rational) -> bool {
    (1..=5).any(|k| {
        let unit = Rational::new(1, 1 << k);
        unit >= shortest && written == unit.scaled(n as i64, 1)
    })
}

/// The pitch at staff `position` under `clef` and `key`: the step and
/// octave from where it sits, the alteration from the key signature.
pub fn pitch_at(position: i32, clef: Clef, key: Key) -> Option<Pitch> {
    // Diatonic step number (C0 = 0) of the bottom line.
    let bottom = match (clef.sign(), clef.line()) {
        (ClefSign::F, _) => 4 + 7 * 2,
        (ClefSign::C, line) => 7 * 4 - 2 * (line as i32 - 1),
        _ => 2 + 7 * 4,
    } + 7 * clef.octave_change() as i32;
    let diatonic = bottom + position;
    let steps = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];
    let step = steps[diatonic.rem_euclid(7) as usize];
    let octave = diatonic.div_euclid(7);
    let alter = key_alter(step, key.fifths());
    Pitch::new(step, alter, i8::try_from(octave).ok()?).ok()
}

/// A duration one note or rest can show: a whole note down to a 64th,
/// plain, dotted or double-dotted.
fn writable(duration: Rational) -> bool {
    (0..=6).any(|k| {
        let base = Rational::new(1, 1 << k);
        duration == base || duration == base.scaled(3, 2) || duration == base.scaled(7, 4)
    })
}

fn key_alter(step: Step, fifths: i8) -> i8 {
    const SHARPS: [Step; 7] = [
        Step::F,
        Step::C,
        Step::G,
        Step::D,
        Step::A,
        Step::E,
        Step::B,
    ];
    const FLATS: [Step; 7] = [
        Step::B,
        Step::E,
        Step::A,
        Step::D,
        Step::G,
        Step::C,
        Step::F,
    ];
    let n = fifths.unsigned_abs() as usize;
    if fifths > 0 && SHARPS[..n.min(7)].contains(&step) {
        1
    } else if fifths < 0 && FLATS[..n.min(7)].contains(&step) {
        -1
    } else {
        0
    }
}

/// The voice for a measure's events, or `None` if they can't be made to
/// fill `length` (the caller then falls back to a measure rest).
#[cfg(test)]
pub fn voice_events(events: &[RawEvent], length: Rational, clef: Clef, key: Key) -> Option<Voice> {
    tied_voice(events, length, clef, key).map(|(voice, _)| voice)
}

/// Pitches tied on to the next note, per event of a voice.
pub type Ties = Vec<Vec<Pitch>>;

/// [`voice_events`], with the pitches each event ties on to the next.
fn tied_voice(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<(Voice, Ties)> {
    let durations = solve(events, length)?;
    // Each duration must be one written note value (a full-measure rest
    // is written as such, whatever its length).
    let single_measure_rest = events.len() == 1
        && matches!(
            events[0].kind,
            RawEventKind::Rest | RawEventKind::MeasureRest
        )
        && durations[0] == length;
    let ratios: Vec<Option<(u8, u8)>> = events
        .iter()
        .zip(&durations)
        .map(|(e, &d)| ratio_of(e, d))
        .collect();
    if !single_measure_rest
        && !ratios
            .iter()
            .zip(&durations)
            .all(|(&r, &d)| writable(written(r, d)))
    {
        return None;
    }
    // The tuplet groups, closed where the solver closed them.
    let mut tuplets = Vec::new();
    let mut open = CLOSED;
    let mut first = 0;
    for (i, (&ratio, &d)) in ratios.iter().zip(&durations).enumerate() {
        let Some((n, m)) = ratio else {
            continue;
        };
        if open == CLOSED {
            first = i;
        }
        open = advance_group(open, ratio, d)?;
        if open == CLOSED {
            tuplets.push(Tuplet {
                first,
                last: i,
                actual: n,
                normal: m,
            });
        }
    }
    // An accidental holds for the rest of the measure at its staff
    // position; elsewhere the key signature decides.
    let mut held: HashMap<i32, i8> = HashMap::new();
    let mut ties: Ties = vec![Vec::new(); events.len()];
    let events = events
        .iter()
        .zip(durations)
        .zip(&mut ties)
        .map(|((event, duration), tied)| match &event.kind {
            RawEventKind::Rest | RawEventKind::MeasureRest => Some(Event::rest(duration)),
            RawEventKind::Notes(raw_heads) => {
                let mut heads: Vec<NoteHead> = Vec::new();
                for head in raw_heads {
                    if let Some(alter) = head.accidental {
                        held.insert(head.position, alter);
                    }
                    let in_key = pitch_at(head.position, clef, key)?;
                    let pitch = match held.get(&head.position) {
                        Some(&alter) => Pitch::new(in_key.step(), alter, in_key.octave()).ok()?,
                        None => in_key,
                    };
                    if !heads.iter().any(|h| h.pitch == pitch) {
                        heads.push(NoteHead::new(pitch));
                    }
                    if head.tied && !tied.contains(&pitch) {
                        tied.push(pitch);
                    }
                }
                (!heads.is_empty()).then(|| Event::chord(heads, duration))
            }
        })
        .collect::<Option<Vec<Event>>>()?;
    let voice = Voice::with_tuplets(events, length, tuplets).ok()?;
    Some((voice, ties))
}

/// A measure's voices, as [`measure_voices`] reads them.
#[derive(Debug)]
pub struct MeasureVoices {
    pub voices: Vec<Voice>,
    /// Per voice, the pitches each event ties on to the next note.
    pub ties: Vec<Ties>,
    /// A voice was only partly written and has been filled out.
    pub uncertain: bool,
}

/// The voices for a measure's events: one if they fill it as one, else
/// two split on their voice hints (unhinted events go with voice 1).
/// When one of the two voices is only partly written, it is filled out
/// with rests at the end and the result marked uncertain.
pub fn measure_voices(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<MeasureVoices> {
    let solve = |events: &[RawEvent]| tied_voice(events, length, clef, key);
    let done = |voices: Vec<(Voice, Ties)>, uncertain| {
        let (voices, ties) = voices.into_iter().unzip();
        Some(MeasureVoices {
            voices,
            ties,
            uncertain,
        })
    };
    let (upper, lower): (Vec<RawEvent>, Vec<RawEvent>) =
        events.iter().cloned().partition(|e| e.voice != Some(2));
    let split = !lower.is_empty() && !upper.is_empty();
    if split {
        if let (Some(a), Some(b)) = (solve(&upper), solve(&lower)) {
            return done(vec![a, b], false);
        }
    }
    if let Some(voice) = solve(events) {
        return done(vec![voice], false);
    }
    if !split {
        return None;
    }
    let padded = |events: &[RawEvent]| {
        let filled = longest_fill(events, length)?;
        let mut events = events.to_vec();
        events.extend(rests_for(length - filled));
        solve(&events)
    };
    let voices = match (solve(&upper), solve(&lower)) {
        (Some(a), None) => vec![a, padded(&lower)?],
        (None, Some(b)) => vec![padded(&upper)?, b],
        _ => return None,
    };
    done(voices, true)
}

/// Rests adding up to `left`, longest first.
fn rests_for(mut left: Rational) -> Vec<RawEvent> {
    let mut rests = Vec::new();
    for k in 0..=6 {
        let value = Rational::new(1, 1 << k);
        while value <= left {
            rests.push(RawEvent {
                kind: RawEventKind::Rest,
                durations: vec![(value, 0.0)],
                voice: None,
                tuplet: None,
            });
            left = left - value;
        }
    }
    rests
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(position: i32, durations: &[(i64, i64, f64)]) -> RawEvent {
        RawEvent {
            kind: RawEventKind::Notes(vec![RawHead::plain(position)]),
            durations: durations
                .iter()
                .map(|&(n, d, c)| (Rational::new(n, d), c))
                .collect(),
            voice: None,
            tuplet: None,
        }
    }

    #[test]
    fn solver_uses_a_costlier_reading_to_make_the_measure_add_up() {
        // Four eighths read as quarters for one note: 4/4 needs the
        // cheap reading everywhere except the cheapest alternative.
        let events = vec![
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0), (1, 8, 1.0)]),
            notes(0, &[(1, 4, 0.0), (1, 8, 1.5)]),
            notes(0, &[(1, 8, 0.0)]),
        ];
        let chosen = solve(&events, Rational::WHOLE).unwrap();
        assert_eq!(chosen[2], Rational::new(1, 8));
        assert_eq!(chosen[3], Rational::new(1, 4));
    }

    #[test]
    fn three_eighths_too_many_become_a_triplet() {
        let eighth_or_triplet = || notes(0, &[(1, 8, 0.0), (1, 12, 2.0)]);
        let events = vec![
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0)]),
            eighth_or_triplet(),
            eighth_or_triplet(),
            eighth_or_triplet(),
            notes(0, &[(1, 4, 0.0)]),
        ];
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(
            voice.tuplets(),
            &[Tuplet {
                first: 2,
                last: 4,
                actual: 3,
                normal: 2
            }]
        );
    }

    #[test]
    fn solver_gives_up_when_nothing_fits() {
        let events = vec![
            notes(0, &[(1, 2, 0.0)]),
            notes(0, &[(1, 2, 0.0)]),
            notes(0, &[(1, 2, 0.0)]),
        ];
        assert!(solve(&events, Rational::WHOLE).is_none());
    }

    #[test]
    fn an_accidental_holds_until_the_end_of_the_measure() {
        let head = |position, accidental| RawEvent {
            kind: RawEventKind::Notes(vec![RawHead {
                position,
                accidental,
                tied: false,
            }]),
            durations: vec![(Rational::QUARTER, 0.0)],
            voice: None,
            tuplet: None,
        };
        // F5 in G major is F#; a natural cancels it for later F5s in the
        // measure but not for F4.
        let events = [
            head(8, None),
            head(8, Some(0)),
            head(8, None),
            head(1, None),
        ];
        let voice = voice_events(
            &events,
            Rational::WHOLE,
            Clef::treble(),
            Key::new(1).unwrap(),
        )
        .unwrap();
        let alters: Vec<i8> = voice
            .events()
            .iter()
            .map(|e| match e {
                Event::Chord { notes, .. } => notes[0].pitch.alter(),
                _ => panic!("expected notes"),
            })
            .collect();
        assert_eq!(alters, vec![1, 0, 0, 1]);
    }

    #[test]
    fn pitches_follow_clef_and_key() {
        let treble = Clef::treble();
        let e4 = pitch_at(0, treble, Key::c_major()).unwrap();
        assert_eq!((e4.step(), e4.octave()), (Step::E, 4));
        let f5 = pitch_at(8, treble, Key::new(1).unwrap()).unwrap();
        assert_eq!((f5.step(), f5.alter(), f5.octave()), (Step::F, 1, 5));
        let g2 = pitch_at(0, Clef::bass(), Key::c_major()).unwrap();
        assert_eq!((g2.step(), g2.octave()), (Step::G, 2));
        let b_flat = pitch_at(4, treble, Key::new(-1).unwrap()).unwrap();
        assert_eq!((b_flat.step(), b_flat.alter()), (Step::B, -1));
        let e3 = pitch_at(0, Clef::new(ClefSign::G, 2, -1).unwrap(), Key::c_major()).unwrap();
        assert_eq!(e3.octave(), 3);
    }

    fn in_voice(mut event: RawEvent, voice: u8) -> RawEvent {
        event.voice = Some(voice);
        event
    }

    #[test]
    fn two_voices_that_each_fill_the_measure_are_kept_apart() {
        let events = vec![
            in_voice(notes(6, &[(1, 2, 0.0)]), 1),
            in_voice(notes(0, &[(1, 4, 0.0)]), 2),
            in_voice(notes(1, &[(1, 4, 0.0)]), 2),
            in_voice(notes(7, &[(1, 2, 0.0)]), 1),
            in_voice(notes(2, &[(1, 2, 0.0)]), 2),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(!uncertain);
        assert_eq!(voices.len(), 2);
        assert_eq!(voices[0].events().len(), 2);
        assert_eq!(voices[1].events().len(), 3);
    }

    #[test]
    fn a_partly_written_second_voice_is_filled_with_rests() {
        let events = vec![
            in_voice(notes(6, &[(1, 2, 0.0)]), 1),
            in_voice(notes(0, &[(1, 4, 0.0)]), 2),
            in_voice(notes(7, &[(1, 2, 0.0)]), 1),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(uncertain);
        assert_eq!(voices.len(), 2);
        assert!(matches!(voices[1].events()[1], Event::Rest { .. }));
    }

    #[test]
    fn hints_are_ignored_when_one_voice_fills_the_measure() {
        // Stems flip with pitch in a single melody: a "voice 2" that
        // can't stand alone means the hints were wrong.
        let events = vec![
            in_voice(notes(0, &[(1, 4, 0.0)]), 1),
            in_voice(notes(8, &[(1, 4, 0.0)]), 2),
            in_voice(notes(1, &[(1, 4, 0.0)]), 1),
            in_voice(notes(9, &[(1, 4, 0.0)]), 2),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(!uncertain);
        assert_eq!(voices.len(), 1);
    }

    #[test]
    fn a_printed_five_makes_a_quintuplet() {
        // Five sixteenths under a "5" in the time of a quarter, then a
        // dotted half.
        let fifth = || RawEvent {
            tuplet: Some((5, 4)),
            ..notes(0, &[(1, 16, 2.0), (1, 20, 0.2)])
        };
        let mut events: Vec<RawEvent> = (0..5).map(|_| fifth()).collect();
        events.push(notes(0, &[(3, 4, 0.0)]));
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(
            voice.tuplets(),
            &[Tuplet {
                first: 0,
                last: 4,
                actual: 5,
                normal: 4
            }]
        );
    }

    #[test]
    fn a_printed_six_is_one_sextuplet_not_two_triplets() {
        let sixth = || RawEvent {
            tuplet: Some((6, 4)),
            ..notes(0, &[(1, 16, 2.0), (1, 24, 0.2)])
        };
        let mut events: Vec<RawEvent> = (0..6).map(|_| sixth()).collect();
        events.push(notes(0, &[(3, 4, 0.0)]));
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(voice.tuplets().len(), 1);
        assert_eq!((voice.tuplets()[0].actual, voice.tuplets()[0].last), (6, 5));
    }
}
