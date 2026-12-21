use transcribr_ir::{Event, Rational, Score};

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

fn lcm(a: i64, b: i64) -> i64 {
    a / gcd(a, b) * b
}

/// Picks the smallest `divisions` (ticks per quarter note) such that every
/// event duration in the score converts to a whole number of ticks.
/// `duration_ticks` below relies on this: it is the reason `divisions` is
/// computed from the score rather than hardcoded to, say, 1.
pub fn divisions_for(score: &Score) -> i64 {
    let mut result: i64 = 1;
    for part in score.parts() {
        for measure in part.measures() {
            for voice in measure.voices() {
                for event in voice.events() {
                    result = lcm(result, event.duration().den());
                }
            }
            for harmony in measure.harmonies() {
                result = lcm(result, harmony.offset.den());
            }
            for direction in measure.directions() {
                result = lcm(result, direction.offset.den());
            }
        }
    }
    result
}

/// `duration` expressed in ticks, given `divisions` ticks per quarter
/// note. Exact: `divisions_for` guarantees the division has no remainder
/// for every duration actually present in the score it was computed from.
pub fn duration_ticks(duration: Rational, divisions: i64) -> i64 {
    let ticks = duration.num() * 4 * divisions;
    assert_eq!(
        ticks % duration.den(),
        0,
        "duration {duration:?} does not divide evenly at divisions={divisions}; \
         caller must compute divisions with divisions_for first"
    );
    ticks / duration.den()
}

pub fn event_ticks(event: &Event, divisions: i64) -> i64 {
    duration_ticks(event.duration(), divisions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::{skeleton, Key, Time};

    #[test]
    fn whole_note_skeleton_uses_divisions_one() {
        let names = vec!["Flute".to_string()];
        let score = skeleton(&names, 2, Key::c_major(), Time::new(4, 4).unwrap()).unwrap();
        assert_eq!(divisions_for(&score), 1);
    }

    #[test]
    fn exact_tick_conversion() {
        assert_eq!(duration_ticks(Rational::QUARTER, 24), 24);
        assert_eq!(duration_ticks(Rational::EIGHTH, 24), 12);
        assert_eq!(duration_ticks(Rational::WHOLE, 24), 96);
    }
}
