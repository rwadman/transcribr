//! Which notes are beamed together, for notation drawn straight from our
//! MusicXML. Score editors beam by the time signature themselves, so
//! exported scores leave it to them.

use transcribr_ir::{Event, Rational, Time, Voice};

use crate::note_type::type_and_dots;

/// A note's beams: `(level, what it does there)`, as MusicXML's `<beam>`.
pub(crate) type Beams = Vec<(u8, &'static str)>;

/// The beams of each of `voice`'s events in a measure of `time`.
pub(crate) fn beams(voice: &Voice, time: Time) -> Vec<Beams> {
    let events = voice.events();
    let length = events
        .iter()
        .fold(Rational::ZERO, |sum, e| sum + e.duration());
    // A measure shorter than its time is most often a pickup, which ends
    // where a full one does.
    let full = time.measure_length();
    let mut onset = if length < full {
        full - length
    } else {
        Rational::ZERO
    };
    let mut notes = Vec::new();
    for (i, event) in events.iter().enumerate() {
        let tuplet = voice.tuplet_of(i);
        let written = tuplet.map_or(event.duration(), |t| {
            event.duration().scaled(t.actual as i64, t.normal as i64)
        });
        let (flags, dots) = match (event, type_and_dots(written)) {
            (Event::Chord { .. }, Some((name, dots))) => (flags(name), dots),
            _ => (0, 0),
        };
        notes.push(Note {
            onset,
            end: onset + event.duration(),
            flags,
            dots,
            tuplet: tuplet.map(|t| (t.first, t.last)),
        });
        onset = onset + event.duration();
    }

    let starts = group_starts(time, &notes);
    let group = |at: Rational| starts.iter().filter(|&&s| s <= at).count();
    // A tuplet over more than one group is beamed as one all the same.
    let key = |note: &Note| match note.tuplet {
        Some((first, last)) if group(notes[first].onset) != group(notes[last].onset) => {
            (0, first + 1)
        }
        _ => (group(note.onset), 0),
    };
    let mut result = vec![Beams::new(); notes.len()];
    let mut first = 0;
    while first < notes.len() {
        let mut end = first + 1;
        if notes[first].flags > 0 {
            while end < notes.len()
                && notes[end].flags > 0
                && key(&notes[end]) == key(&notes[first])
            {
                end += 1;
            }
            if end - first > 1 {
                for (i, beams) in result[first..end].iter_mut().enumerate() {
                    *beams = beams_of(&notes[first..end], i);
                }
            }
        }
        first = end;
    }
    result
}

struct Note {
    onset: Rational,
    end: Rational,
    /// How many flags it has alone; 0 for a rest too.
    flags: u8,
    dots: u8,
    /// The first and last event of its tuplet.
    tuplet: Option<(usize, usize)>,
}

fn flags(name: &str) -> u8 {
    match name {
        "eighth" => 1,
        "16th" => 2,
        "32nd" => 3,
        "64th" => 4,
        _ => 0,
    }
}

/// The beams of note `i` of those beamed together.
fn beams_of(notes: &[Note], i: usize) -> Beams {
    (1..=notes[i].flags)
        .map(|level| {
            let before = i > 0 && notes[i - 1].flags >= level;
            let after = notes.get(i + 1).is_some_and(|n| n.flags >= level);
            let kind = match (before, after) {
                (true, true) => "continue",
                (true, false) => "end",
                (false, true) => "begin",
                // Alone at its level: towards the note it completes.
                _ if i + 1 == notes.len() || (i > 0 && notes[i - 1].dots > 0) => "backward hook",
                _ => "forward hook",
            };
            (level, kind)
        })
        .collect()
}

/// Where each group of notes beamed together starts: every beat, but in
/// 4/4 and by the half note, every half measure or half note that has
/// nothing shorter than eighths.
fn group_starts(time: Time, notes: &[Note]) -> Vec<Rational> {
    let (beats, unit) = (time.beats() as i64, time.beat_type() as i64);
    let length = time.measure_length();
    if unit >= 8 {
        let sizes: Vec<i64> = match beats {
            b if b % 3 == 0 => vec![3; (b / 3) as usize],
            _ if unit > 8 => vec![unit / 4; (beats * 4 / unit + 1) as usize],
            5 => vec![3, 2],
            // Twos, and a three last if it's odd.
            b => {
                let mut sizes = vec![2; (b / 2) as usize];
                if let Some(last) = sizes.last_mut() {
                    *last += b % 2;
                }
                sizes
            }
        };
        let mut at = 0;
        return sizes
            .iter()
            .map(|size| {
                let start = Rational::new(at, unit);
                at += size;
                start
            })
            .collect();
    }
    let halves = unit < 4 || beats == 4;
    let mut starts = Vec::new();
    let mut at = Rational::ZERO;
    while at < length {
        let half = at + Rational::HALF;
        let plain = notes
            .iter()
            .filter(|n| n.end > at && n.onset < half)
            .all(|n| n.tuplet.is_none() && n.flags <= 1 && n.dots == 0);
        starts.push(at);
        if halves && !plain {
            starts.push(at + Rational::QUARTER);
        }
        at = if halves { half } else { at + Rational::QUARTER };
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::{Pitch, Step, Tuplet};

    /// The primary beams of a voice in `time`, as groups' sizes; each
    /// event `(num, den)`, a rest if negative.
    fn groups(time: (u8, u8), events: &[(i64, i64)], tuplets: Vec<Tuplet>) -> Vec<usize> {
        let mut sizes = Vec::new();
        for beams in all(time, events, tuplets) {
            match beams.first() {
                Some((1, "begin")) => sizes.push(1),
                Some((1, "continue" | "end")) => *sizes.last_mut().unwrap() += 1,
                None => {}
                other => panic!("{other:?}"),
            }
        }
        sizes
    }

    fn all(time: (u8, u8), events: &[(i64, i64)], tuplets: Vec<Tuplet>) -> Vec<Beams> {
        let pitch = Pitch::new(Step::C, 0, 5).unwrap();
        let events: Vec<Event> = events
            .iter()
            .map(|&(num, den)| match num {
                n if n < 0 => Event::rest(Rational::new(-n, den)),
                n => Event::note(pitch, Rational::new(n, den)),
            })
            .collect();
        let length = events
            .iter()
            .fold(Rational::ZERO, |sum, e| sum + e.duration());
        let voice = Voice::with_tuplets(events, length, tuplets).unwrap();
        beams(&voice, Time::new(time.0, time.1).unwrap())
    }

    const E: (i64, i64) = (1, 8);
    const S: (i64, i64) = (1, 16);

    #[test]
    fn eighths_group_by_the_time() {
        assert_eq!(groups((4, 4), &[E; 8], vec![]), [4, 4]);
        assert_eq!(groups((2, 2), &[E; 8], vec![]), [4, 4]);
        assert_eq!(groups((3, 4), &[E; 6], vec![]), [2, 2, 2]);
        assert_eq!(groups((6, 8), &[E; 6], vec![]), [3, 3]);
        assert_eq!(groups((5, 8), &[E; 5], vec![]), [3, 2]);
        assert_eq!(groups((7, 8), &[E; 7], vec![]), [2, 2, 3]);
        // A pickup is grouped as the end of a measure.
        assert_eq!(groups((3, 4), &[E; 3], vec![]), [2]);
    }

    #[test]
    fn sixteenths_group_by_the_beat() {
        let half = [E, S, S, E, E];
        assert_eq!(groups((4, 4), &[half, half].concat(), vec![]), [3, 2, 3, 2]);
    }

    #[test]
    fn rests_and_longer_notes_break_beams() {
        let events = [E, (-1, 8), E, E, E, (1, 4), E];
        assert_eq!(groups((4, 4), &events, vec![]), [2]);
    }

    #[test]
    fn tuplets_are_beamed_whole() {
        let tuplet = |first, last, actual, normal| Tuplet {
            first,
            last,
            actual,
            normal,
        };
        let triplets = vec![tuplet(0, 2, 3, 2), tuplet(3, 5, 3, 2)];
        assert_eq!(groups((2, 4), &[(1, 12); 6], triplets), [3, 3]);
        // Five eighths in the time of four.
        let quintuplet = vec![tuplet(0, 4, 5, 4)];
        assert_eq!(groups((2, 4), &[(1, 10); 5], quintuplet), [5]);
    }

    #[test]
    fn shorter_notes_have_hooks_and_second_beams() {
        let beams = all((2, 4), &[(3, 16), S, E, S, S], vec![]);
        assert_eq!(beams[0], [(1, "begin")]);
        assert_eq!(beams[1], [(1, "end"), (2, "backward hook")]);
        assert_eq!(beams[2], [(1, "begin")]);
        assert_eq!(beams[3], [(1, "continue"), (2, "begin")]);
        assert_eq!(beams[4], [(1, "end"), (2, "end")]);
        let beams = all((1, 4), &[S, (3, 16)], vec![]);
        assert_eq!(beams[0], [(1, "begin"), (2, "forward hook")]);
    }
}
