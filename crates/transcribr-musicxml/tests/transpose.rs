use transcribr_ir::{skeleton, Key, Time, Transpose};
use transcribr_musicxml::{check_musicxml, write_verified};

#[test]
fn a_transposing_part_says_how_it_sounds() {
    let tenor = Transpose {
        diatonic: -1,
        chromatic: -2,
        octave_change: -1,
    };
    let score = skeleton(&["Part 1".to_string()], 2, Key::c_major(), Time::common())
        .unwrap()
        .with_instrument(0, "Tenor Saxophone", Some(tenor));
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    assert!(check_musicxml(xml).is_ok());
    assert!(xml.contains("<part-name>Tenor Saxophone</part-name>"));
    assert_eq!(xml.matches("<transpose>").count(), 1);
    assert!(xml.contains("<chromatic>-2</chromatic>"));
    assert!(xml.contains("<octave-change>-1</octave-change>"));
    // After the clef, as the XSD orders <attributes>.
    assert!(xml.find("</clef>").unwrap() < xml.find("<transpose>").unwrap());
}
