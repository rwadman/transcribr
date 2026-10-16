use transcribr_ir::{Key, Measure, MeasureAttributes, PartBuilder, Score, Time};
use transcribr_musicxml::{check_musicxml, write_verified, CheckError};

fn rests(n: usize) -> Vec<Measure> {
    let time = Time::new(4, 4).unwrap();
    (0..n)
        .map(|i| {
            let attrs = if i == 0 {
                MeasureAttributes {
                    clef: None,
                    key: Some(Key::c_major()),
                    time: Some(time),
                }
            } else {
                MeasureAttributes::default()
            };
            Measure::rest(time.measure_length(), attrs)
        })
        .collect()
}

#[test]
fn system_breaks_flags_and_multi_rests_are_written_and_verified() {
    let mut measures = rests(8);
    measures[2] = measures[2].clone().with_multi_rest(4);
    measures[4] = measures[4].clone().with_new_system();
    measures[7] = measures[7].clone().with_flag();
    let part = PartBuilder::new().finish("Trumpet", measures).unwrap();
    let score = Score::new(vec![part]).unwrap();

    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    assert_eq!(xml.matches("<multiple-rest>4</multiple-rest>").count(), 1);
    assert_eq!(xml.matches(r#"<print new-system="yes"/>"#).count(), 1);
    assert_eq!(xml.matches(">?</words>").count(), 1);
}

fn one_part(measures_xml: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0">
  <part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list>
  <part id="P1">{measures_xml}</part>
</score-partwise>"#
    )
}

const REST: &str = "<note><rest measure=\"yes\"/><duration>4</duration><voice>1</voice></note>";
const NOTE: &str = "<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>";

fn first_measure(multi_rest: Option<&str>, body: &str) -> String {
    let style = multi_rest
        .map(|n| format!("<measure-style><multiple-rest>{n}</multiple-rest></measure-style>"))
        .unwrap_or_default();
    format!(
        "<measure number=\"1\"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time>{style}</attributes>{body}</measure>"
    )
}

fn measure(number: usize, body: &str) -> String {
    format!("<measure number=\"{number}\">{body}</measure>")
}

#[test]
fn checker_rejects_multi_rest_past_end_of_part() {
    let xml = one_part(&(first_measure(Some("3"), REST) + &measure(2, REST)));
    assert!(matches!(
        check_musicxml(&xml),
        Err(CheckError::MultiRestOverrun { remaining: 1, .. })
    ));
}

#[test]
fn checker_rejects_notes_inside_multi_rest() {
    let xml = one_part(&(first_measure(Some("2"), REST) + &measure(2, NOTE)));
    assert!(matches!(
        check_musicxml(&xml),
        Err(CheckError::NotesInsideMultiRest { .. })
    ));
}

#[test]
fn checker_rejects_multi_rest_count_below_two() {
    let xml = one_part(&first_measure(Some("1"), REST));
    assert!(matches!(
        check_musicxml(&xml),
        Err(CheckError::BadMultiRestCount { .. })
    ));
}

#[test]
fn checker_accepts_well_formed_multi_rest() {
    let xml = one_part(&(first_measure(Some("2"), REST) + &measure(2, REST) + &measure(3, NOTE)));
    assert_eq!(check_musicxml(&xml), Ok(()));
}
