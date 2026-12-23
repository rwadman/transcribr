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

#[test]
fn repeats_endings_and_jumps_are_written() {
    use transcribr_ir::{BarStyle, Structure};
    let measure = |structure: Structure| {
        Measure::rest(Rational::WHOLE, MeasureAttributes::default()).with_structure(structure)
    };
    let first = Measure::rest(
        Rational::WHOLE,
        MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::new(4, 4).unwrap()),
        },
    )
    .with_structure(Structure {
        repeat_start: true,
        segno: true,
        ..Structure::default()
    });
    let measures = vec![
        first,
        measure(Structure {
            ending_start: Some("1.".into()),
            ending_stop: Some(("1.".into(), true)),
            repeat_end: true,
            ..Structure::default()
        }),
        measure(Structure {
            ending_start: Some("2.".into()),
            ending_stop: Some(("2.".into(), false)),
            jumps: vec!["D.S. al Coda".into()],
            right_bar: BarStyle::Double,
            ..Structure::default()
        }),
        measure(Structure {
            coda: true,
            right_bar: BarStyle::Final,
            ..Structure::default()
        }),
    ];
    let score = Score::new(vec![PartBuilder::new().finish("Lead", measures).unwrap()]).unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    assert!(check_musicxml(xml).is_ok());
    for expected in [
        r#"<repeat direction="forward"/>"#,
        r#"<repeat direction="backward"/>"#,
        r#"<ending number="1" type="start">1.</ending>"#,
        r#"<ending number="1" type="stop"/>"#,
        r#"<ending number="2" type="discontinue"/>"#,
        "<segno/>",
        "<coda/>",
        r#"<sound dalsegno="segno"/>"#,
        "<bar-style>light-light</bar-style>",
        "<bar-style>light-heavy</bar-style>",
    ] {
        assert!(xml.contains(expected), "missing {expected}");
    }
}

#[test]
fn dynamics_hairpins_rehearsal_tempo_and_text_are_written() {
    use transcribr_ir::{Direction, DirectionKind};
    let at = |n: i64, kind: DirectionKind, below: bool| Direction {
        offset: Rational::new(n, 4),
        kind,
        below,
    };
    let c = Pitch::new(Step::C, 0, 5).unwrap();
    let events = (0..4).map(|_| Event::note(c, Rational::QUARTER)).collect();
    let directions = vec![
        at(0, DirectionKind::Rehearsal("A".into()), false),
        at(
            0,
            DirectionKind::Tempo {
                beat: Rational::QUARTER,
                dotted: false,
                per_minute: 92,
            },
            false,
        ),
        at(0, DirectionKind::Words("Swing".into()), false),
        at(0, DirectionKind::Dynamic("mf".into()), true),
        at(1, DirectionKind::WedgeStart { crescendo: true }, true),
        at(3, DirectionKind::WedgeStop, true),
        at(3, DirectionKind::Dynamic("weird".into()), true),
    ];
    let measure = Measure::new(
        MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::new(4, 4).unwrap()),
        },
        vec![Voice::new(events, Rational::WHOLE).unwrap()],
    )
    .unwrap()
    .with_directions(directions);
    let score = Score::new(vec![PartBuilder::new()
        .finish("Lead", vec![measure])
        .unwrap()])
    .unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    let xml = &verified.musicxml;
    for expected in [
        "<rehearsal>A</rehearsal>",
        "<per-minute>92</per-minute>",
        r#"<sound tempo="92"/>"#,
        "<words>Swing</words>",
        "<mf/>",
        r#"<wedge type="crescendo" number="1"/>"#,
        r#"<wedge type="stop" number="1"/>"#,
        "<other-dynamics>weird</other-dynamics>",
        r#"placement="below""#,
    ] {
        assert!(xml.contains(expected), "missing {expected}");
    }
}

#[test]
fn checker_rejects_an_unclosed_hairpin() {
    use transcribr_musicxml::CheckError;
    let xml = r#"<?xml version="1.0"?><score-partwise version="4.0"><part-list><score-part id="P1"><part-name>x</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes><direction><direction-type><wedge type="crescendo" number="1"/></direction-type></direction><note><rest measure="yes"/><duration>4</duration><voice>1</voice></note></measure></part></score-partwise>"#;
    assert!(matches!(
        check_musicxml(xml),
        Err(CheckError::BadWedge { .. })
    ));
}

#[test]
fn only_the_fine_itself_is_where_the_music_ends() {
    use transcribr_ir::Structure;
    for (words, sound) in [
        ("Fine", r#"<sound fine="yes"/>"#),
        ("D.S. al Fine", r#"<sound dalsegno="segno"/>"#),
        ("D.C. al Fine", r#"<sound dacapo="yes"/>"#),
    ] {
        let attributes = MeasureAttributes {
            clef: None,
            key: Some(Key::c_major()),
            time: Some(Time::common()),
        };
        let only = Measure::rest(Rational::WHOLE, attributes).with_structure(Structure {
            jumps: vec![words.into()],
            ..Structure::default()
        });
        let part = PartBuilder::new().finish("Lead", vec![only]).unwrap();
        let verified = write_verified(&Score::new(vec![part]).unwrap());
        assert!(!verified.fell_back_to_skeleton);
        assert!(verified.musicxml.contains(sound), "{words}");
    }
}
