use transcribr_ir::{Barline, Key, Measure, MeasureAttributes, PartBuilder, Rational, Score, Time};
use transcribr_musicxml::{check_musicxml, write_verified, CheckError};

fn measures(count: usize) -> Vec<Measure> {
    (0..count)
        .map(|i| {
            let attributes = if i == 0 {
                MeasureAttributes {
                    clef: None,
                    key: Some(Key::c_major()),
                    time: Some(Time::new(4, 4).unwrap()),
                }
            } else {
                MeasureAttributes::default()
            };
            Measure::rest(Rational::WHOLE, attributes)
        })
        .collect()
}

fn xml(measures: Vec<Measure>) -> String {
    let score = Score::new(vec![PartBuilder::new().finish("Solo", measures).unwrap()]).unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    verified.musicxml
}

/// The XML on one line, without its indentation.
fn compact(xml: &str) -> String {
    xml.lines().map(str::trim).collect()
}

#[test]
fn barlines_are_written_where_they_belong() {
    let mut m = measures(4);
    m[0] = m[0].clone().with_barline(Barline::Double);
    m[1] = m[1].clone().with_repeat_start();
    m[2] = m[2].clone().with_barline(Barline::RepeatEnd);
    m[3] = m[3].clone().with_barline(Barline::Final);
    let xml = compact(&xml(m));
    let measure = |n: usize| {
        let start = xml.find(&format!("<measure number=\"{n}\"")).unwrap();
        let end = start + xml[start..].find("</measure>").unwrap();
        &xml[start..end]
    };
    assert!(measure(1)
        .contains("<barline location=\"right\"><bar-style>light-light</bar-style></barline>"));
    // A start-repeat comes before the measure's music.
    let second = measure(2);
    let repeat = second.find("<repeat direction=\"forward\"/>").unwrap();
    assert!(second.contains("<barline location=\"left\"><bar-style>heavy-light</bar-style>"));
    assert!(repeat < second.find("<note>").unwrap());
    assert!(
        measure(3).contains("<bar-style>light-heavy</bar-style><repeat direction=\"backward\"/>")
    );
    assert!(measure(4).contains("<bar-style>light-heavy</bar-style></barline>"));
    assert!(!measure(4).contains("<repeat"));
}

#[test]
fn the_checker_refuses_bad_barlines() {
    let good = xml(vec![measures(1)[0]
        .clone()
        .with_barline(Barline::RepeatEnd)]);
    assert_eq!(check_musicxml(&good), Ok(()));
    for bad in [
        good.replace("light-heavy", "thick-thin"),
        good.replace("backward", "forward"),
        good.replace("location=\"right\"", "location=\"top\""),
    ] {
        assert!(
            matches!(check_musicxml(&bad), Err(CheckError::BadBarline { .. })),
            "{bad}"
        );
    }
}
