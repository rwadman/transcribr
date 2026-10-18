use transcribr_ir::{
    Event, Key, Measure, MeasureAttributes, NoteHead, PartBuilder, Pitch, Rational, Score, Step,
    Time, Voice,
};
use transcribr_musicxml::{check_musicxml, write_verified};

#[test]
fn slashes_are_written_as_slash_noteheads() {
    let slash = NoteHead {
        slash: true,
        ..NoteHead::new(Pitch::new(Step::B, 0, 4).unwrap())
    };
    let events = (0..4)
        .map(|_| Event::chord(vec![slash.clone()], Rational::QUARTER))
        .collect();
    let measure = Measure::new(
        MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::new(4, 4).unwrap()),
        },
        vec![Voice::new(events, Rational::WHOLE).unwrap()],
    )
    .unwrap();
    let score = Score::new(vec![PartBuilder::new()
        .finish("Solo", vec![measure])
        .unwrap()])
    .unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    assert!(check_musicxml(&verified.musicxml).is_ok());
    assert_eq!(
        verified
            .musicxml
            .matches("<notehead>slash</notehead>")
            .count(),
        4
    );
}

#[test]
fn x_noteheads_are_written_as_x() {
    let x = NoteHead {
        cross: true,
        ..NoteHead::new(Pitch::new(Step::G, 0, 5).unwrap())
    };
    let events = (0..4)
        .map(|_| Event::chord(vec![x.clone()], Rational::QUARTER))
        .collect();
    let measure = Measure::new(
        MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::new(4, 4).unwrap()),
        },
        vec![Voice::new(events, Rational::WHOLE).unwrap()],
    )
    .unwrap();
    let score = Score::new(vec![PartBuilder::new()
        .finish("Drums", vec![measure])
        .unwrap()])
    .unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    assert!(check_musicxml(&verified.musicxml).is_ok());
    assert_eq!(
        verified.musicxml.matches("<notehead>x</notehead>").count(),
        4
    );
}
