use transcribr_ir::{
    Event, Key, Mark, Measure, MeasureAttributes, PartBuilder, Pitch, Rational, Score, Step, Time,
    Voice,
};
use transcribr_musicxml::{check_musicxml, write_verified};

fn note(marks: &[Mark]) -> Event {
    let pitch = Pitch::new(Step::B, 0, 4).unwrap();
    Event::note(pitch, Rational::QUARTER).with_marks(marks.to_vec())
}

fn written(bars: Vec<Vec<Event>>) -> String {
    let measures = bars
        .into_iter()
        .enumerate()
        .map(|(i, events)| {
            let attributes = MeasureAttributes {
                clef: None,
                key: (i == 0).then(Key::c_major),
                time: (i == 0).then(|| Time::new(4, 4).unwrap()),
            };
            Measure::new(
                attributes,
                vec![Voice::new(events, Rational::WHOLE).unwrap()],
            )
            .unwrap()
        })
        .collect();
    let part = PartBuilder::new().finish("Alto", measures).unwrap();
    let verified = write_verified(&Score::new(vec![part]).unwrap());
    assert!(!verified.fell_back_to_skeleton);
    assert!(check_musicxml(&verified.musicxml).is_ok());
    // Without the indentation.
    verified.musicxml.lines().map(str::trim).collect()
}

#[test]
fn a_note_has_all_its_marks() {
    let xml = written(vec![vec![
        note(&[Mark::Accent, Mark::Staccato, Mark::Fermata, Mark::Accent]),
        note(&[Mark::TrillLine]),
        note(&[Mark::Stopped, Mark::Fall]),
        note(&[Mark::DoitWavy]),
    ]]);
    for expected in [
        "<notations><articulations><staccato/><accent/></articulations>\
         <fermata type=\"upright\"/></notations>",
        "<ornaments><trill-mark/><wavy-line type=\"start\" number=\"1\"/>\
         <wavy-line type=\"stop\" number=\"1\"/></ornaments>",
        "<technical><stopped/></technical><articulations><falloff/></articulations>",
        "<doit line-shape=\"straight\" line-type=\"wavy\"/>",
    ] {
        assert!(xml.contains(expected), "{expected} not in {xml}");
    }
}

#[test]
fn glissandos_end_at_the_next_note() {
    let xml = written(vec![
        vec![
            note(&[Mark::Glissando]),
            note(&[Mark::GlissandoWavy]),
            note(&[]),
            // On into the next bar.
            note(&[Mark::Glissando]),
        ],
        vec![
            note(&[]),
            // Into a rest, and at the end of the piece: none.
            note(&[Mark::Glissando]),
            Event::rest(Rational::QUARTER),
            note(&[Mark::GlissandoWavy]),
        ],
    ]);
    let ends = |tag: &str, kind: &str| {
        xml.split(&format!("<{tag} "))
            .skip(1)
            .filter(|s| {
                s.split('>')
                    .next()
                    .unwrap()
                    .contains(&format!("type=\"{kind}\""))
            })
            .count()
    };
    assert_eq!((ends("slide", "start"), ends("slide", "stop")), (2, 2));
    assert_eq!(
        (ends("glissando", "start"), ends("glissando", "stop")),
        (1, 1)
    );
}

#[test]
fn a_fermata_can_be_over_a_rest() {
    let rest = |d| Event::rest(d).with_marks(vec![Mark::Fermata, Mark::Accent]);
    let xml = written(vec![
        vec![rest(Rational::WHOLE)],
        vec![rest(Rational::HALF), Event::rest(Rational::HALF)],
    ]);
    assert_eq!(xml.matches("<fermata").count(), 2);
    assert!(!xml.contains("accent"));
}

#[test]
fn lyrics_say_which_part_of_a_word_they_are() {
    use transcribr_ir::{AfterSyllable, Lyric};
    let c = Pitch::new(Step::C, 0, 5).unwrap();
    let lyric = |num, verse, text: &str, then| Lyric {
        offset: Rational::new(num, 4),
        verse,
        text: text.into(),
        then,
    };
    let measure = |attributes, lyrics| {
        let events = vec![
            Event::note(c, Rational::QUARTER),
            Event::note(c, Rational::QUARTER),
            Event::rest(Rational::HALF),
        ];
        let voice = Voice::new(events, Rational::WHOLE).unwrap();
        Measure::new(attributes, vec![voice])
            .unwrap()
            .with_lyrics(lyrics)
    };
    let attributes = MeasureAttributes {
        clef: None,
        key: Some(Key::c_major()),
        time: Some(Time::new(4, 4).unwrap()),
    };
    let measures = vec![
        measure(
            attributes,
            vec![
                lyric(0, 1, "Hal", AfterSyllable::Hyphen),
                lyric(1, 1, "le", AfterSyllable::Hyphen),
                lyric(1, 2, "Oh", AfterSyllable::Space),
                // Nobody sings a rest, nor two syllables at once.
                lyric(2, 1, "not", AfterSyllable::Space),
                lyric(1, 1, "nor", AfterSyllable::Space),
            ],
        ),
        measure(
            MeasureAttributes::default(),
            vec![lyric(0, 1, "lu", AfterSyllable::Extender)],
        ),
    ];
    let part = PartBuilder::new().finish("Voice", measures).unwrap();
    let verified = write_verified(&Score::new(vec![part]).unwrap());
    assert!(!verified.fell_back_to_skeleton);
    let xml: String = verified.musicxml.lines().map(str::trim).collect();
    let written = |verse, syllabic, text, more| {
        format!(
            "<lyric number=\"{verse}\"><syllabic>{syllabic}</syllabic>\
             <text>{text}</text>{more}</lyric>"
        )
    };
    assert_eq!(xml.matches("<lyric").count(), 4);
    assert!(xml.contains(&written(1, "begin", "Hal", "")));
    let second = written(1, "middle", "le", "") + &written(2, "single", "Oh", "");
    assert!(xml.contains(&(second + "</note>")), "{xml}");
    assert!(xml.contains(&written(1, "end", "lu", "<extend/>")));
}
