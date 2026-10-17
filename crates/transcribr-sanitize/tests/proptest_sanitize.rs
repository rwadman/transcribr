//! Arbitrary, often nonsensical recognition output must always become a
//! score whose written MusicXML passes the checker without needing the
//! skeleton fallback.

mod arb;

use arb::arb_page;
use proptest::prelude::*;
use transcribr_sanitize::sanitize;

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
