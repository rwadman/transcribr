//! Arbitrary, often nonsensical recognition output must always become a
//! score whose written MusicXML passes the checker without needing the
//! skeleton fallback.

use proptest::prelude::*;
use transcribr_sanitize::{sanitize, RawMeasure, RawPage, RawStaff, RawSystem};

fn arb_measure() -> impl Strategy<Value = RawMeasure> {
    (prop::option::weighted(0.2, 0u32..40), any::<bool>()).prop_map(|(multi_rest, uncertain)| {
        RawMeasure {
            multi_rest,
            uncertain,
        }
    })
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
