use transcribr_ir::{
    ChordKind, ChordNote, Degree, DegreeKind, Event, Harmony, Key, Measure, MeasureAttributes,
    PartBuilder, Pitch, Rational, Score, Step, Time, Voice,
};
use transcribr_musicxml::{check_musicxml, write_verified};

fn chord(offset: Rational, step: Step, alter: i8, kind: ChordKind, text: &str) -> Harmony {
    Harmony {
        offset,
        root: Some(ChordNote { step, alter }),
        kind,
        text: text.into(),
        bass: None,
        degrees: Vec::new(),
    }
}

fn score(events: Vec<Event>, harmonies: Vec<Harmony>) -> Score {
    let measure = Measure::new(
        MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::new(4, 4).unwrap()),
        },
        vec![Voice::new(events, Rational::WHOLE).unwrap()],
    )
    .unwrap()
    .with_harmonies(harmonies);
    Score::new(vec![PartBuilder::new()
        .finish("Lead", vec![measure])
        .unwrap()])
    .unwrap()
}

#[test]
fn chord_symbols_are_written_before_their_notes() {
    let c = Pitch::new(Step::C, 0, 5).unwrap();
    let events = vec![
        Event::note(c, Rational::HALF),
        Event::note(c, Rational::HALF),
    ];
    let mut b7 = chord(Rational::HALF, Step::B, -1, ChordKind::Dominant, "7♭9");
    b7.degrees.push(Degree {
        value: 9,
        alter: -1,
        kind: DegreeKind::Add,
    });
    b7.bass = Some(ChordNote {
        step: Step::D,
        alter: 0,
    });
    let harmonies = vec![
        chord(Rational::ZERO, Step::F, 0, ChordKind::MinorSeventh, "m7"),
        b7,
        // Between the notes: written with an offset.
        chord(Rational::new(3, 4), Step::E, -1, ChordKind::Major, ""),
    ];
    let verified = write_verified(&score(events, harmonies));
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    assert!(check_musicxml(xml).is_ok());
    assert_eq!(xml.matches("<harmony").count(), 3);
    assert!(xml.contains(r#"<kind text="m7">minor-seventh</kind>"#));
    assert!(xml.contains("<root-alter>-1</root-alter>"));
    assert!(xml.contains("<bass-step>D</bass-step>"));
    assert!(xml.contains("<degree-value>9</degree-value>"));
    assert!(xml.contains("<offset>"));
    // The first chord comes before the first note.
    assert!(xml.find("<harmony").unwrap() < xml.find("<note").unwrap());
}

#[test]
fn chord_symbols_over_a_measure_rest_are_kept() {
    let harmonies = vec![
        chord(Rational::ZERO, Step::C, 0, ChordKind::Major, ""),
        chord(Rational::HALF, Step::G, 0, ChordKind::Dominant, "7"),
    ];
    let xml = write_verified(&score(vec![Event::rest(Rational::WHOLE)], harmonies)).musicxml;
    assert!(check_musicxml(&xml).is_ok());
    assert_eq!(xml.matches("<harmony").count(), 2);
}
