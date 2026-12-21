//! The whole run from input files to verified output, shared by the CLI
//! and the desktop app: recognize pages, open a review [`Session`], and
//! write the score through [`transcribr_musicxml::write_verified`].

pub mod instrument;

use std::path::{Path, PathBuf};

use image::GrayImage;
use transcribr_ir::Score;
use transcribr_omr::PageLayout;
use transcribr_sanitize::{Attributes, ChoiceError, Reading, ReadingError, Session};

pub use instrument::Instrument;

/// One page as recognized.
pub struct RecognizedPage {
    /// The page after binarizing, deskewing and denoising: the image the
    /// session's pixel boxes refer to.
    pub image: GrayImage,
    /// The page as scanned, straightened the same way, for showing to a
    /// person: the same size as `image`, so the boxes fit it too.
    pub display: GrayImage,
    pub layout: PageLayout,
    pub dpi: f64,
    /// How far the page was turned to straighten it, in degrees.
    pub angle: f64,
}

/// Load → preprocess → layout and symbols (PLAN.md §3) for every page of
/// `inputs`, read as consecutive pages in the order given. `on_page` is
/// called as each page is done.
pub fn recognize(
    inputs: &[PathBuf],
    mut on_page: impl FnMut(usize, &RecognizedPage),
) -> Result<Vec<RecognizedPage>, transcribr_input::InputError> {
    let mut pages = Vec::new();
    for input in inputs {
        pages.extend(transcribr_input::load_pages(input)?);
    }
    let mut recognized = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        let binary = transcribr_input::preprocess::binarize_sauvola(&page.gray, 25, 0.2);
        let (deskewed, angle) = transcribr_input::preprocess::deskew(&binary);
        let image = transcribr_input::preprocess::denoise(&deskewed);
        let layout = transcribr_omr::analyze_page(&image);
        let page = RecognizedPage {
            image,
            display: transcribr_input::preprocess::straighten(&page.gray, angle),
            layout,
            dpi: page.dpi,
            angle,
        };
        on_page(index, &page);
        recognized.push(page);
    }
    Ok(recognized)
}

/// The review session for recognized pages, with no instrument set.
pub fn session(pages: &[RecognizedPage]) -> Session {
    let raw: Vec<_> = pages.iter().map(|p| p.layout.to_raw_page()).collect();
    Session::from_pages(&raw)
}

/// The instrument the first input's file or folder name suggests for
/// `session`, if it has a single part. A transposing instrument is not
/// suggested for a part in the octave-down treble clef: that's a tenor
/// voice, and no wind part is written that way.
pub fn guess_instrument(session: &Session, inputs: &[PathBuf]) -> Option<Instrument> {
    if session.parts.len() != 1 {
        return None;
    }
    let guess = instrument::guess(inputs.first()?)?;
    let score = session.score();
    let in_8vb = score.parts()[0].measures()[0]
        .attributes()
        .clef
        .is_some_and(|c| c.octave_change() != 0);
    (!(in_8vb && guess.transpose.is_some())).then_some(guess)
}

/// The score to write: the session's chosen readings, with a single part
/// named and transposed for the session's instrument.
pub fn output_score(session: &Session) -> (Score, Option<Instrument>) {
    let score = session.score();
    let instrument = session.instrument.as_deref().and_then(instrument::parse);
    // A full score's parts would each need their own name.
    match (instrument, score.parts().len()) {
        (Some(instrument), 1) => (
            score.with_instrument(0, instrument.name, instrument.transpose),
            Some(instrument),
        ),
        _ => (score, None),
    }
}

/// A score written out and verified.
pub struct Written {
    pub bytes: Vec<u8>,
    /// Verification failed and a blank skeleton was written instead.
    pub fell_back_to_skeleton: bool,
}

/// Writes `score` as MusicXML, or as compressed `.mxl` if `mxl` is set,
/// through [`transcribr_musicxml::write_verified`].
pub fn write(score: &Score, mxl: bool) -> Written {
    let verified = transcribr_musicxml::write_verified(score);
    let bytes = if mxl {
        transcribr_musicxml::write_mxl(&verified.musicxml)
            .unwrap_or_else(|e| panic!("writing .mxl container failed: {e}"))
    } else {
        verified.musicxml.into_bytes()
    };
    Written {
        bytes,
        fell_back_to_skeleton: verified.fell_back_to_skeleton,
    }
}

/// Whether `path` asks for compressed output.
pub fn is_mxl(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mxl"))
}

/// One measure of `part` as reading `reading` would write it, as a
/// verified one-measure MusicXML score with the clef, key and time in
/// force there, for showing the reading as notation. `None` if there is
/// no such measure or reading.
pub fn reading_musicxml(
    session: &Session,
    part: usize,
    measure: usize,
    reading: usize,
) -> Option<String> {
    let m = session.parts.get(part)?.measures.get(measure)?;
    let reading = m.readings.get(reading)?.clone();
    Some(snippet(session, part, measure, reading).musicxml)
}

/// [`reading_musicxml`] for a reading written by hand, which isn't in
/// the session yet: an error if it doesn't fit the measure or can't be
/// written.
pub fn draft_musicxml(
    session: &Session,
    part: usize,
    measure: usize,
    reading: &Reading,
) -> Result<String, ChoiceError> {
    let m = session
        .parts
        .get(part)
        .ok_or(ChoiceError::NoPart(part))?
        .measures
        .get(measure)
        .ok_or(ChoiceError::NoMeasure { part, measure })?;
    let invalid = |error| ChoiceError::Invalid {
        part,
        measure,
        error,
    };
    m.check(reading).map_err(invalid)?;
    let written = snippet(session, part, measure, reading.clone());
    if written.fell_back_to_skeleton {
        return Err(invalid(ReadingError::Unwritable));
    }
    Ok(written.musicxml)
}

/// [`Session::edit`], once [`draft_musicxml`] has checked that the
/// reading can be written: one that can't would blank the whole score.
pub fn edit(
    session: &mut Session,
    part: usize,
    measure: usize,
    reading: Reading,
) -> Result<usize, ChoiceError> {
    draft_musicxml(session, part, measure, &reading)?;
    session.edit(part, measure, reading)
}

/// `part`'s measure `measure` (which must exist) alone, as `reading`
/// would write it.
fn snippet(
    session: &Session,
    part: usize,
    measure: usize,
    reading: Reading,
) -> transcribr_musicxml::Verified {
    let source = &session.parts[part];
    let mut in_force = Attributes::default();
    for earlier in &source.measures[..=measure] {
        let a = earlier.attributes;
        in_force.clef = a.clef.or(in_force.clef);
        in_force.key = a.key.or(in_force.key);
        in_force.time = a.time.or(in_force.time);
    }
    let mut one = source.measures[measure].clone();
    one.attributes = in_force;
    one.new_system = false;
    one.count = 1;
    one.multi_rest = false;
    one.readings = vec![reading];
    one.chosen = 0;
    // Shown as a candidate, not as something to review.
    one.reviewed = true;
    let snippet = Session {
        parts: vec![transcribr_sanitize::SessionPart {
            name: String::new(),
            measures: vec![one],
        }],
        instrument: None,
    };
    transcribr_musicxml::write_verified(&snippet.score())
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::Rational;
    use transcribr_sanitize::{
        Bounds, RawEvent, RawEventKind, RawHead, RawMeasure, RawPage, RawStaff, RawSystem,
    };

    fn note(position: i32, duration: (i64, i64), tied: bool) -> RawEvent {
        RawEvent {
            kind: RawEventKind::Notes(vec![RawHead {
                tied,
                ..RawHead::plain(position)
            }]),
            durations: vec![(Rational::new(duration.0, duration.1), 0.0)],
            tuplet: None,
            voice: None,
            x: 0,
        }
    }

    /// Two systems of a single staff: full measures, a short one (to
    /// flag), a tie across the barline and a time change.
    fn page() -> RawPage {
        let bounds = Some(Bounds {
            x0: 10,
            y0: 20,
            x1: 110,
            y1: 60,
        });
        let quarters = |n: usize, tied_last: bool| {
            (0..n)
                .map(|i| note(i as i32, (1, 4), tied_last && i + 1 == n))
                .collect()
        };
        let first = RawMeasure {
            bounds,
            clef: Some(transcribr_sanitize::RawClef::Treble),
            key: Some(-2),
            time: Some((4, 4)),
            events: quarters(4, true),
            ..RawMeasure::default()
        };
        let staff = |measures| RawSystem {
            staves: vec![RawStaff { measures }],
        };
        RawPage {
            systems: vec![
                staff(vec![
                    first,
                    RawMeasure {
                        bounds,
                        events: quarters(3, false),
                        ..RawMeasure::default()
                    },
                ]),
                staff(vec![
                    RawMeasure {
                        bounds,
                        time: Some((3, 4)),
                        events: quarters(3, false),
                        ..RawMeasure::default()
                    },
                    RawMeasure::default(),
                ]),
            ],
        }
    }

    #[test]
    fn every_reading_writes_a_verified_measure() {
        let session = Session::from_pages(&[page()]);
        assert!(!session.flagged().is_empty());
        for (p, part) in session.parts.iter().enumerate() {
            for (m, measure) in part.measures.iter().enumerate() {
                for r in 0..measure.readings.len() {
                    let xml = reading_musicxml(&session, p, m, r).unwrap();
                    let at = format!("part {p} measure {m} reading {r}");
                    assert!(transcribr_musicxml::check_musicxml(&xml).is_ok(), "{at}");
                    assert_eq!(xml.matches("<measure ").count(), 1, "{at}");
                    assert!(xml.contains("<clef>") && xml.contains("<time>"), "{at}");
                    assert!(!xml.contains(">?</words>"), "{at}: shown unflagged");
                }
            }
        }
        assert!(reading_musicxml(&session, 0, 99, 0).is_none());
        assert!(reading_musicxml(&session, 0, 0, 99).is_none());
    }

    #[test]
    fn a_reading_that_cant_be_written_is_refused() {
        use transcribr_sanitize::{Fraction, ReadingEvent};
        let mut session = Session::from_pages(&[page()]);
        let before = session.clone();
        let mut reading = session.parts[0].measures[0].readings[0].clone();
        let ReadingEvent::Notes { pitches, .. } = reading.voices[0].events[0].clone() else {
            panic!("the first measure starts with a note");
        };
        let note = |num, den| ReadingEvent::Notes {
            duration: Fraction { num, den },
            pitches: pitches.clone(),
            tied: Vec::new(),
            slash: false,
        };
        // Five eighths add up with a dotted quarter, but aren't one note.
        reading.voices[0].events = vec![note(5, 8), note(3, 8)];
        reading.voices[0].tuplets.clear();
        assert_eq!(
            edit(&mut session, 0, 0, reading.clone()),
            Err(ChoiceError::Invalid {
                part: 0,
                measure: 0,
                error: ReadingError::Unwritable
            })
        );
        assert_eq!(session, before);

        reading.voices[0].events = vec![note(1, 2), note(3, 8), note(1, 8)];
        let xml = draft_musicxml(&session, 0, 0, &reading).unwrap();
        assert!(xml.contains("<dot/>"), "{xml}");
        let index = edit(&mut session, 0, 0, reading).unwrap();
        assert_eq!(reading_musicxml(&session, 0, 0, index).unwrap(), xml);
        assert!(!session.flagged().contains(&(0, 0)));
    }

    #[test]
    fn a_voice_can_be_added_or_removed_by_hand() {
        use transcribr_sanitize::{Fraction, ReadingEvent, ReadingVoice};
        let mut session = Session::from_pages(&[page()]);
        let mut reading = session.parts[0].measures[0].readings[0].clone();
        assert_eq!(reading.voices.len(), 1);
        // A second voice resting through the bar.
        reading.voices.push(ReadingVoice {
            events: vec![ReadingEvent::Rest {
                duration: Fraction { num: 1, den: 1 },
            }],
            tuplets: Vec::new(),
        });
        let xml = draft_musicxml(&session, 0, 0, &reading).unwrap();
        assert!(xml.contains("<backup>"), "{xml}");
        assert!(xml.contains("<voice>2</voice>"), "{xml}");
        let index = edit(&mut session, 0, 0, reading.clone()).unwrap();
        assert_eq!(session.parts[0].measures[0].readings[index].voices.len(), 2);

        // And taken away again.
        reading.voices.remove(0);
        let index = edit(&mut session, 0, 0, reading).unwrap();
        let xml = reading_musicxml(&session, 0, 0, index).unwrap();
        assert!(!xml.contains("<voice>2</voice>"), "{xml}");
    }

    #[test]
    fn snippets_carry_the_time_in_force() {
        let session = Session::from_pages(&[page()]);
        let xml = reading_musicxml(&session, 0, 3, 0).unwrap();
        assert!(xml.contains("<beats>3</beats>"), "{xml}");
        assert!(xml.contains("<fifths>-2</fifths>"), "{xml}");
    }

    #[test]
    fn written_output_round_trips() {
        let session = Session::from_pages(&[page()]);
        let (score, _) = output_score(&session);
        let plain = write(&score, false);
        assert!(!plain.fell_back_to_skeleton);
        let mxl = write(&score, true);
        assert_eq!(&mxl.bytes[..2], b"PK");
        assert!(is_mxl(Path::new("a/b.MXL")));
        assert!(!is_mxl(Path::new("a/b.musicxml")));
    }
}
