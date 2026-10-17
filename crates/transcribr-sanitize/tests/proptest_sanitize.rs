//! Arbitrary, often nonsensical recognition output must always become a
//! score whose written MusicXML passes the checker without needing the
//! skeleton fallback.

use proptest::prelude::*;
use transcribr_ir::Rational;
use transcribr_sanitize::{
    sanitize, RawClef, RawEvent, RawEventKind, RawHead, RawMeasure, RawPage, RawStaff, RawSystem,
};

fn arb_clef() -> impl Strategy<Value = RawClef> {
    prop_oneof![
        Just(RawClef::Treble),
        Just(RawClef::Treble8vb),
        Just(RawClef::Bass),
        Just(RawClef::Bass8vb),
        Just(RawClef::Percussion),
    ]
}

/// Events with arbitrary readings: chords far off the staff, durations
/// no note can show (1/3, 5/16), whole rests among other events.
fn arb_event() -> impl Strategy<Value = RawEvent> {
    let kind = prop_oneof![
        prop::collection::vec(
            (
                prop_oneof![-40i32..60, 0i32..3],
                prop::option::of(-3i8..=3),
                any::<bool>()
            ),
            1..4
        )
        .prop_map(|heads| {
            RawEventKind::Notes(
                heads
                    .into_iter()
                    .map(|(position, accidental, tied)| RawHead {
                        position,
                        accidental,
                        tied,
                    })
                    .collect(),
            )
        }),
        Just(RawEventKind::Rest),
        Just(RawEventKind::MeasureRest),
    ];
    let duration = prop_oneof![
        (0u32..6).prop_map(|k| Rational::new(1, 1 << k)),
        (1i64..8, 1i64..17).prop_map(|(n, d)| Rational::new(n, d)),
        (
            1i64..4,
            prop_oneof![Just(10i64), Just(20), Just(28), Just(36)]
        )
            .prop_map(|(n, d)| Rational::new(n, d)),
    ];
    let voice = prop_oneof![Just(None), Just(Some(1u8)), Just(Some(2u8))];
    // Printed tuplet numbers, the odd one unlikely (0:0, 4:7).
    let tuplet = prop::option::of((0u8..12, 0u8..12));
    (
        kind,
        prop::collection::vec((duration, 0.0f64..3.0), 1..4),
        voice,
        tuplet,
    )
        .prop_map(|(kind, durations, voice, tuplet)| RawEvent {
            kind,
            durations,
            voice,
            tuplet,
        })
}

/// Measures with arbitrary, often unrepresentable signatures: keys past
/// seven accidentals, beat types that aren't powers of two, zero beats.
fn arb_measure() -> impl Strategy<Value = RawMeasure> {
    (
        prop::option::weighted(0.2, 0u32..40),
        any::<bool>(),
        prop::option::weighted(0.3, arb_clef()),
        prop::option::weighted(0.3, -10i8..=10),
        prop::option::weighted(0.3, (0u32..300, 0u32..40)),
        prop::collection::vec(arb_event(), 0..8),
    )
        .prop_map(
            |(multi_rest, uncertain, clef, key, time, events)| RawMeasure {
                multi_rest,
                uncertain,
                clef,
                key,
                time,
                events,
            },
        )
}

fn arb_page() -> impl Strategy<Value = RawPage> {
    let staff =
        prop::collection::vec(arb_measure(), 0..8).prop_map(|measures| RawStaff { measures });
    let system = prop::collection::vec(staff, 0..5).prop_map(|staves| RawSystem { staves });
    prop::collection::vec(system, 0..5).prop_map(|systems| RawPage { systems })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn sanitized_output_always_verifies(pages in prop::collection::vec(arb_page(), 0..3)) {
        let score = sanitize(&pages);
        let verified = transcribr_musicxml::write_verified(&score);
        prop_assert!(!verified.fell_back_to_skeleton);
        prop_assert!(transcribr_musicxml::check_musicxml(&verified.musicxml).is_ok());

        let expected_parts = pages.iter().flat_map(|p| &p.systems).map(|s| s.staves.len()).max().unwrap_or(0).max(1);
        prop_assert_eq!(score.parts().len(), expected_parts);
    }
}
