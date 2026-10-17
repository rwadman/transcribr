use proptest::prelude::*;
use transcribr_ir::{
    Event, Key, Measure, MeasureAttributes, PartBuilder, Pitch, Rational, Score, Step, Time,
    Tuplet, Voice,
};
use transcribr_musicxml::{check_musicxml, write_verified, CheckError};

fn first_attributes() -> MeasureAttributes {
    MeasureAttributes {
        clef: None,
        key: Some(Key::c_major()),
        time: Some(Time::new(4, 4).unwrap()),
    }
}

/// Groups of three notes, each group written as `written` values in the
/// time of two, then rests (power-of-two values) to fill a 4/4 measure.
fn triplet_measure(written: &[Rational]) -> Option<Measure> {
    let pitch = Pitch::new(Step::C, 0, 5).unwrap();
    let mut events = Vec::new();
    let mut tuplets = Vec::new();
    let mut total = Rational::ZERO;
    for &w in written {
        let sounding = w.scaled(2, 3);
        if total + sounding.scaled(3, 1) > Rational::WHOLE {
            break;
        }
        let first = events.len();
        for _ in 0..3 {
            events.push(Event::note(pitch, sounding));
            total = total + sounding;
        }
        tuplets.push(Tuplet {
            first,
            last: first + 2,
            actual: 3,
            normal: 2,
        });
    }
    let mut left = Rational::WHOLE - total;
    for k in 0..=5 {
        let value = Rational::new(1, 1 << k);
        while value <= left {
            events.push(Event::rest(value));
            left = left - value;
        }
    }
    if !left.is_zero() {
        return None;
    }
    let voice = Voice::with_tuplets(events, Rational::WHOLE, tuplets).ok()?;
    Measure::new(first_attributes(), vec![voice]).ok()
}

fn score(measure: Measure) -> Score {
    Score::new(vec![PartBuilder::new()
        .finish("Solo", vec![measure])
        .unwrap()])
    .unwrap()
}

#[test]
fn a_triplet_is_written_with_its_bracket_and_ratio() {
    let measure = triplet_measure(&[Rational::EIGHTH]).unwrap();
    let verified = write_verified(&score(measure));
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    assert_eq!(xml.matches("<actual-notes>3</actual-notes>").count(), 3);
    assert_eq!(xml.matches(r#"<tuplet type="start""#).count(), 1);
    assert_eq!(xml.matches(r#"<tuplet type="stop""#).count(), 1);
    assert_eq!(xml.matches("<type>eighth</type>").count(), 3);
}

#[test]
fn checker_rejects_an_unclosed_tuplet() {
    let measure = triplet_measure(&[Rational::EIGHTH]).unwrap();
    let xml = write_verified(&score(measure)).musicxml;
    let broken = xml.replacen(r#"<tuplet type="stop" number="1"/>"#, "", 1);
    assert!(matches!(
        check_musicxml(&broken),
        Err(CheckError::UnclosedTuplet { .. })
    ));
}

proptest! {
    #[test]
    fn triplet_measures_always_verify(picks in prop::collection::vec(0usize..3, 0..6)) {
        let values = [Rational::QUARTER, Rational::EIGHTH, Rational::SIXTEENTH];
        let written: Vec<Rational> = picks.iter().map(|&i| values[i]).collect();
        if let Some(measure) = triplet_measure(&written) {
            let verified = write_verified(&score(measure));
            prop_assert!(!verified.fell_back_to_skeleton);
            prop_assert!(check_musicxml(&verified.musicxml).is_ok());
        }
    }
}
