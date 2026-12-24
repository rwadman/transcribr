//! Titles and credits in the written score.

use transcribr_ir::{skeleton, Heading, Key, Time};
use transcribr_musicxml::write_verified;

fn written(heading: Heading) -> String {
    let score = skeleton(&["Flute".into()], 2, Key::c_major(), Time::common()).unwrap();
    let verified = write_verified(&score.with_heading(heading));
    assert!(!verified.fell_back_to_skeleton);
    verified.musicxml.lines().map(str::trim).collect()
}

#[test]
fn titles_and_credits_are_written_before_the_parts() {
    let xml = written(Heading {
        title: Some("Rock & Roll".into()),
        composer: Some("A. Bee".into()),
        lyricist: Some("C. Dee".into()),
        arranger: Some("E. Eff".into()),
        part: Some("Flute".into()),
        ..Heading::default()
    });
    assert!(xml.contains(
        "<work><work-title>Rock &amp; Roll</work-title></work>\
         <identification>\
         <creator type=\"composer\">A. Bee</creator>\
         <creator type=\"lyricist\">C. Dee</creator>\
         <creator type=\"arranger\">E. Eff</creator>\
         </identification><part-list>"
    ));
}

#[test]
fn what_is_not_known_is_left_out() {
    let xml = written(Heading::default());
    assert!(!xml.contains("<work>") && !xml.contains("<identification>"));
}
