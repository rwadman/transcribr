//! Arbitrary, often nonsensical recognition output must always become a
//! score whose written MusicXML passes the checker without needing the
//! skeleton fallback.

mod arb;

use arb::arb_page;
use proptest::prelude::*;
use transcribr_sanitize::{sanitize, RawPage, Session};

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

    /// Saved and loaded, recognition output is exactly the same: the
    /// choices kept when the bars are corrected are found by comparing
    /// readings built from it, costs included.
    #[test]
    fn raw_pages_survive_saving(pages in prop::collection::vec(arb_page(), 0..3)) {
        let json = serde_json::to_string(&pages).unwrap();
        let loaded: Vec<RawPage> = serde_json::from_str(&json).unwrap();
        prop_assert_eq!(format!("{loaded:?}"), format!("{pages:?}"));
        prop_assert_eq!(Session::from_pages(&loaded), Session::from_pages(&pages));
    }
}
