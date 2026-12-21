use transcribr_ir::{
    Event, Key, Measure, MeasureAttributes, NoteHead, PartBuilder, Pitch, Rational, Score, Step,
    Time, Voice,
};
use transcribr_musicxml::write_verified;

fn head(step: Step, alter: i8) -> NoteHead {
    NoteHead::new(Pitch::new(step, alter, 4).unwrap())
}

fn measure(attributes: MeasureAttributes, heads: Vec<NoteHead>) -> Measure {
    let events = heads
        .into_iter()
        .map(|h| Event::chord(vec![h], Rational::QUARTER))
        .collect();
    Measure::new(
        attributes,
        vec![Voice::new(events, Rational::WHOLE).unwrap()],
    )
    .unwrap()
}

/// The accidentals written, in order, one per note ("" for none).
fn accidentals(xml: &str) -> Vec<&str> {
    xml.split("<note>")
        .skip(1)
        .map(|note| {
            note.split_once("<accidental>")
                .and_then(|(_, rest)| rest.split_once("</accidental>"))
                .map_or("", |(a, _)| a)
        })
        .collect()
}

#[test]
fn accidentals_follow_the_key_and_last_for_the_measure() {
    let mut part = PartBuilder::new();
    let tie = part.ties.open();
    part.ties.close(tie).unwrap();
    let g_major = MeasureAttributes {
        clef: None,
        key: Some(Key::new(1).unwrap()),
        time: Some(Time::common()),
    };
    let first = measure(
        g_major,
        vec![
            // F♯ is in the key; F needs a natural, once.
            head(Step::F, 1),
            head(Step::F, 0),
            head(Step::F, 0),
            NoteHead {
                tie_start: Some(tie),
                ..head(Step::B, -1)
            },
        ],
    );
    let second = measure(
        MeasureAttributes::default(),
        vec![
            // Tied over the barline: the flat isn't repeated, and doesn't
            // carry on to the next B♭.
            NoteHead {
                tie_stop: Some(tie),
                ..head(Step::B, -1)
            },
            head(Step::B, -1),
            // A new measure starts from the key again.
            head(Step::F, 0),
            head(Step::C, 1),
        ],
    );
    let score = Score::new(vec![part.finish("Solo", vec![first, second]).unwrap()]).unwrap();
    let verified = write_verified(&score);
    assert!(!verified.fell_back_to_skeleton);
    assert_eq!(
        accidentals(&verified.musicxml),
        ["", "natural", "", "flat", "", "flat", "natural", "sharp"]
    );
}
