//! Notes and rests within a measure: pitches from staff positions, and
//! durations chosen so the measure adds up (PLAN.md §3, "Rhythm: solve
//! it, don't count it").

use std::collections::HashMap;

use transcribr_ir::{Clef, ClefSign, Event, Key, NoteHead, Pitch, Rational, Step};

/// One thing in a measure's voice, as recognized: what it is, and the
/// durations it could have, each with a cost (lower is likelier).
#[derive(Clone, Debug)]
pub struct RawEvent {
    pub kind: RawEventKind,
    pub durations: Vec<(Rational, f64)>,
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
}

impl RawHead {
    pub fn plain(position: i32) -> RawHead {
        RawHead {
            position,
            accidental: None,
        }
    }
}

/// Picks one duration per event so that they add up to exactly
/// `length`, at the lowest total cost. `None` if no combination does.
pub fn solve(events: &[RawEvent], length: Rational) -> Option<Vec<Rational>> {
    if events.len() == 1 && events[0].kind == RawEventKind::MeasureRest {
        return Some(vec![length]);
    }
    // Reachable totals after each event: total -> (cost, chosen
    // duration, total before it).
    let mut layers: Vec<HashMap<Rational, (f64, Rational, Rational)>> = Vec::new();
    let mut reachable: HashMap<Rational, f64> = HashMap::from([(Rational::ZERO, 0.0)]);
    for event in events {
        let options: Vec<(Rational, f64)> = match event.kind {
            RawEventKind::MeasureRest => vec![(Rational::WHOLE, 0.0)],
            _ => event.durations.clone(),
        };
        let mut next: HashMap<Rational, (f64, Rational, Rational)> = HashMap::new();
        for (&total, &cost) in &reachable {
            for &(duration, extra) in &options {
                let sum = total + duration;
                if sum > length {
                    continue;
                }
                let candidate = (cost + extra, duration, total);
                if next.get(&sum).is_none_or(|&(c, _, _)| candidate.0 < c) {
                    next.insert(sum, candidate);
                }
            }
        }
        reachable = next.iter().map(|(&t, &(c, _, _))| (t, c)).collect();
        layers.push(next);
    }
    let mut total = length;
    let mut chosen = Vec::with_capacity(events.len());
    for layer in layers.iter().rev() {
        let &(_, duration, before) = layer.get(&total)?;
        chosen.push(duration);
        total = before;
    }
    chosen.reverse();
    Some(chosen)
}

/// The pitch at staff `position` under `clef` and `key`: the step and
/// octave from where it sits, the alteration from the key signature
/// (accidentals in the measure come later, in M5).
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
pub fn voice_events(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<Vec<Event>> {
    let durations = solve(events, length)?;
    // Each duration must be one written note value (a full-measure rest
    // is written as such, whatever its length).
    let single_measure_rest = events.len() == 1
        && matches!(
            events[0].kind,
            RawEventKind::Rest | RawEventKind::MeasureRest
        )
        && durations[0] == length;
    if !single_measure_rest && !durations.iter().all(|&d| writable(d)) {
        return None;
    }
    // An accidental holds for the rest of the measure at its staff
    // position; elsewhere the key signature decides.
    let mut held: HashMap<i32, i8> = HashMap::new();
    events
        .iter()
        .zip(durations)
        .map(|(event, duration)| match &event.kind {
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
                }
                (!heads.is_empty()).then(|| Event::chord(heads, duration))
            }
        })
        .collect()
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
            }]),
            durations: vec![(Rational::QUARTER, 0.0)],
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
}
