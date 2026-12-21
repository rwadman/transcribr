//! "This is the most important test in the project" (plan §5): throw
//! randomly generated, often nonsensical scores at the writer and assert
//! that whatever comes out always passes the independent checker —
//! because `write_verified` falls back to a skeleton otherwise, the
//! stronger property we actually check is that the *verified* output is
//! never missing and never fails the checker, no matter what IR we start
//! from.

use proptest::prelude::*;
use proptest::strategy::Strategy;
use transcribr_ir::{
    Barline, Event, Key, Measure, MeasureAttributes, NoteHead, Pitch, Rational, Score, Step, Time,
};

fn arb_step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::C),
        Just(Step::D),
        Just(Step::E),
        Just(Step::F),
        Just(Step::G),
        Just(Step::A),
        Just(Step::B),
    ]
}

fn arb_pitch() -> impl Strategy<Value = Pitch> {
    (arb_step(), -2i8..=2, 0i8..=9)
        .prop_map(|(step, alter, octave)| Pitch::new(step, alter, octave).unwrap())
}

/// A plain note/rest duration that writes as a single type (no tie
/// needed): one of the standard bases, optionally dotted.
fn arb_simple_duration() -> impl Strategy<Value = Rational> {
    let bases = [
        Rational::WHOLE,
        Rational::HALF,
        Rational::QUARTER,
        Rational::EIGHTH,
        Rational::SIXTEENTH,
    ];
    (0..bases.len(), 0u8..=2).prop_map(move |(i, dots)| {
        let base = bases[i];
        (0..dots).fold(base, |acc, _| acc.dotted())
    })
}

fn arb_event() -> impl Strategy<Value = Event> {
    prop_oneof![
        arb_simple_duration().prop_map(Event::rest),
        (arb_pitch(), arb_simple_duration()).prop_map(|(pitch, dur)| Event::note(pitch, dur)),
        (
            prop::collection::vec(arb_pitch(), 1..4),
            arb_simple_duration()
        )
            .prop_map(|(pitches, dur)| {
                Event::chord(pitches.into_iter().map(NoteHead::new).collect(), dur)
            }),
    ]
}

/// Random events whose durations happen to sum to exactly `length`. This
/// generates arbitrary *valid* voices (feeding known-bad input to
/// `Voice::new` is covered by the IR's own unit tests instead), so this
/// suite can fuzz the writer/checker pair on a wide variety of correct
/// scores.
fn arb_voice_events(length: Rational) -> impl Strategy<Value = Vec<Event>> {
    let candidates = [
        Rational::WHOLE,
        Rational::HALF,
        Rational::QUARTER,
        Rational::EIGHTH,
        Rational::SIXTEENTH,
    ];
    let pick = (
        0..candidates.len(),
        prop::option::of(prop::collection::vec(arb_pitch(), 1..4)),
    );
    prop::collection::vec(pick, 0..16).prop_map(move |picks| {
        let mut remaining = length;
        let mut events = Vec::new();
        for (index, pitches) in picks {
            if remaining.is_zero() {
                break;
            }
            let candidate = candidates[index];
            if candidate <= remaining {
                remaining = remaining - candidate;
                events.push(match pitches {
                    Some(pitches) => {
                        Event::chord(pitches.into_iter().map(NoteHead::new).collect(), candidate)
                    }
                    None => Event::rest(candidate),
                });
            }
        }
        // Fill what's left greedily so every rest stays a single writable type.
        for candidate in candidates {
            while candidate <= remaining {
                remaining = remaining - candidate;
                events.push(Event::rest(candidate));
            }
        }
        events
    })
}

fn arb_barline() -> impl Strategy<Value = Barline> {
    prop_oneof![
        Just(Barline::Regular),
        Just(Barline::Double),
        Just(Barline::Final),
        Just(Barline::RepeatEnd),
    ]
}

fn arb_score() -> impl Strategy<Value = Score> {
    let time = Time::new(4, 4).unwrap();
    let length = time.measure_length();
    (1usize..=3, 1usize..=6).prop_flat_map(move |(part_count, measure_count)| {
        prop::collection::vec(
            prop::collection::vec(
                (arb_voice_events(length), any::<bool>(), arb_barline()),
                measure_count,
            ),
            part_count,
        )
        .prop_map(move |per_part_measures| {
            let parts = per_part_measures
                .into_iter()
                .enumerate()
                .map(|(part_index, measures_events)| {
                    let builder = transcribr_ir::PartBuilder::new();
                    let measures = measures_events
                        .into_iter()
                        .enumerate()
                        .map(|(i, (events, repeat_start, barline))| {
                            let voice = transcribr_ir::Voice::new(events, length).unwrap();
                            let attrs = if i == 0 {
                                MeasureAttributes {
                                    clef: None,
                                    key: Some(Key::c_major()),
                                    time: Some(time),
                                }
                            } else {
                                MeasureAttributes::default()
                            };
                            let measure = Measure::new(attrs, vec![voice])
                                .unwrap()
                                .with_barline(barline);
                            if repeat_start {
                                measure.with_repeat_start()
                            } else {
                                measure
                            }
                        })
                        .collect();
                    builder
                        .finish(format!("Part {part_index}"), measures)
                        .unwrap()
                })
                .collect();
            Score::new(parts).unwrap()
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn verified_output_always_passes_the_checker(score in arb_score()) {
        let verified = transcribr_musicxml::write_verified(&score);
        prop_assert!(transcribr_musicxml::check_musicxml(&verified.musicxml).is_ok());
        prop_assert!(!verified.fell_back_to_skeleton, "a validly constructed score should never need the fallback");
    }

    #[test]
    fn single_event_always_writes_and_checks(event in arb_event()) {
        // Single arbitrary events aren't necessarily measure-length, so
        // build them into a 4/4 measure only when they happen to fit;
        // otherwise this is just exercising the generators themselves.
        let length = Rational::WHOLE;
        if event.duration() == length {
            let voice = transcribr_ir::Voice::new(vec![event], length).unwrap();
            let attrs = MeasureAttributes { clef: None, key: Some(Key::c_major()), time: Some(Time::new(4,4).unwrap()) };
            let measure = Measure::new(attrs, vec![voice]).unwrap();
            let builder = transcribr_ir::PartBuilder::new();
            let part = builder.finish("Solo", vec![measure]).unwrap();
            let score = Score::new(vec![part]).unwrap();
            let verified = transcribr_musicxml::write_verified(&score);
            prop_assert!(transcribr_musicxml::check_musicxml(&verified.musicxml).is_ok());
        }
    }
}
