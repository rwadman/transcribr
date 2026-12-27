//! Arbitrary, often nonsensical recognition output, for property tests
//! (shared by the integration tests and the crate's own unit tests).

use proptest::prelude::*;
use transcribr_ir::{AfterSyllable, Mark, Rational};
use transcribr_sanitize::{
    RawChord, RawClef, RawEvent, RawEventKind, RawHead, RawMarking, RawMarkingKind, RawMeasure,
    RawPage, RawStaff, RawStructure, RawSystem,
};

pub fn arb_clef() -> impl Strategy<Value = RawClef> {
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
pub fn arb_event() -> impl Strategy<Value = RawEvent> {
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
                        slash: false,
                        cross: false,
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
        prop::collection::vec(prop::sample::select(Mark::NAMES.to_vec()), 0..3),
    )
        .prop_map(|(kind, durations, voice, tuplet, marks)| RawEvent {
            marks: marks.into_iter().map(|(mark, _)| mark).collect(),
            kind,
            durations,
            voice,
            tuplet,
            x: 0,
        })
}

/// Measures with arbitrary, often unrepresentable signatures: keys past
/// seven accidentals, beat types that aren't powers of two, zero beats.
pub fn arb_measure() -> impl Strategy<Value = RawMeasure> {
    (
        prop::option::weighted(0.2, 0u32..40),
        any::<bool>(),
        prop::option::weighted(0.3, arb_clef()),
        prop::option::weighted(0.3, -10i8..=10),
        prop::option::weighted(0.3, (0u32..300, 0u32..40)),
        prop::collection::vec(arb_event(), 0..8),
        prop::option::weighted(0.1, 0u8..4),
        prop::collection::vec(
            (
                prop_oneof![
                    Just("C7"),
                    Just("Fm7♭5"),
                    Just("B♭Δ/D"),
                    Just("N.C."),
                    Just("Swing")
                ],
                0usize..10,
                0usize..10,
                -0.5f64..1.5,
            ),
            0..3,
        ),
        (
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            prop::option::weighted(0.1, "[0-9, .]{0,5}"),
        ),
        prop::collection::vec(
            (
                prop_oneof![
                    Just(RawMarkingKind::Dynamic("mf".into())),
                    Just(RawMarkingKind::Dynamic("weird".into())),
                    Just(RawMarkingKind::WedgeStart { crescendo: true }),
                    Just(RawMarkingKind::WedgeStart { crescendo: false }),
                    Just(RawMarkingKind::WedgeStop),
                    (0usize..3).prop_map(|voice| RawMarkingKind::SlurStart { voice }),
                    (0usize..3).prop_map(|voice| RawMarkingKind::SlurStop { voice }),
                    Just(RawMarkingKind::Rehearsal("A".into())),
                    Just(RawMarkingKind::Tempo {
                        beat_den: 4,
                        dotted: false,
                        per_minute: 120
                    }),
                    Just(RawMarkingKind::Tempo {
                        beat_den: 0,
                        dotted: true,
                        per_minute: 0
                    }),
                    Just(RawMarkingKind::Words("Swing".into())),
                    (
                        0u8..4,
                        prop_oneof![
                            Just(AfterSyllable::Space),
                            Just(AfterSyllable::Hyphen),
                            Just(AfterSyllable::Extender),
                        ]
                    )
                        .prop_map(|(verse, then)| RawMarkingKind::Lyric {
                            verse,
                            text: "la".into(),
                            then,
                        }),
                ],
                0usize..10,
                0usize..10,
                -0.5f64..1.5,
                any::<bool>(),
            ),
            0..4,
        ),
    )
        .prop_map(
            |(multi_rest, uncertain, clef, key, time, events, repeat, chords, form, markings)| {
                RawMeasure {
                    multi_rest,
                    uncertain,
                    count_uncertain: uncertain && multi_rest.is_some(),
                    bounds: None,
                    clef,
                    key,
                    time,
                    events,
                    repeat,
                    markings: markings
                        .into_iter()
                        .map(|(kind, before, before_upper, at, below)| RawMarking {
                            kind,
                            before,
                            before_upper,
                            at,
                            past: at,
                            offset: None,
                            below,
                            lower: false,
                        })
                        .collect(),
                    structure: RawStructure {
                        repeat_start: form.0,
                        repeat_end: form.1,
                        final_bar: form.2,
                        ending_start: form.3.clone(),
                        ending_stop: form.3.map(|n| (n, form.0)),
                        jumps: if form.1 {
                            vec!["D.S. al Coda".into()]
                        } else {
                            Vec::new()
                        },
                        ..Default::default()
                    },
                    chords: chords
                        .into_iter()
                        .map(|(text, before, before_upper, at)| RawChord {
                            text: text.to_string(),
                            before,
                            before_upper,
                            at,
                            offset: None,
                        })
                        .collect(),
                    ..RawMeasure::default()
                }
            },
        )
}

pub fn arb_page() -> impl Strategy<Value = RawPage> {
    let staff =
        prop::collection::vec(arb_measure(), 0..8).prop_map(|measures| RawStaff { measures });
    let system = prop::collection::vec(staff, 0..5).prop_map(|staves| RawSystem {
        staves,
        parts: Vec::new(),
    });
    prop::collection::vec(system, 0..5).prop_map(|systems| RawPage {
        systems,
        ..RawPage::default()
    })
}
