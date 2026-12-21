//! The whole run from input files to verified output, shared by the CLI
//! and the desktop app: recognize pages, open a review [`Session`], and
//! write the score through [`transcribr_musicxml::write_verified`].

pub mod compare;
pub mod instrument;
pub mod merge;
pub mod musescore;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use image::GrayImage;
use transcribr_detector::Detector;
use transcribr_ir::Score;
use transcribr_omr::learned::Found;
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
    /// Read exactly from the PDF's music glyphs rather than from the
    /// image.
    pub exact: bool,
}

/// The pages of `input`, if it is a PDF, read from what it draws (see
/// [`transcribr_vector`]); empty if it isn't a PDF or can't be read so.
/// The pages must be rendered at [`transcribr_vector::DPI`] for the
/// coordinates to match. Setting `TRANSCRIBR_NO_VECTOR` turns this off,
/// to compare with reading the images.
fn vector_layouts(input: &Path) -> Vec<Option<PageLayout>> {
    let is_pdf = input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !is_pdf || std::env::var_os("TRANSCRIBR_NO_VECTOR").is_some() {
        return Vec::new();
    }
    std::fs::read(input)
        .ok()
        .and_then(|data| transcribr_vector::read_pdf(data).ok())
        .unwrap_or_default()
}

/// Where the learned symbol detector's model is looked for:
/// `TRANSCRIBR_DETECTOR` if set (empty for none, to compare with the
/// classical detectors), else `detector.onnx` in transcribr's folder of
/// the user's application data (on macOS
/// `~/Library/Application Support/transcribr`).
pub fn detector_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TRANSCRIBR_DETECTOR") {
        return (!path.is_empty()).then(|| path.into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data = if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".local/share")))
    };
    let path = data?.join("transcribr").join("detector.onnx");
    path.exists().then_some(path)
}

/// The learned symbol detector (PLAN.md M6), loaded once from
/// [`detector_path`]. Without one the classical detectors read the
/// noteheads and rests.
fn detector() -> Option<&'static Mutex<Detector>> {
    static DETECTOR: OnceLock<Option<Mutex<Detector>>> = OnceLock::new();
    DETECTOR
        .get_or_init(|| {
            let path = detector_path()?;
            match Detector::load(&path) {
                Ok(d) => Some(Mutex::new(d)),
                Err(e) => {
                    eprintln!("transcribr: can't load the detector {path:?}: {e}");
                    None
                }
            }
        })
        .as_ref()
}

/// The symbols the learned detector finds on `page` (dark ink on light
/// paper), or `None` without a detector.
fn learned_symbols(page: &GrayImage) -> Option<Vec<Found>> {
    let mut detector = detector()?.lock().ok()?;
    let staff_space = transcribr_detector::staff_space(page)?;
    let found = detector.detect(page, staff_space, 0.3).ok()?;
    Some(
        found
            .into_iter()
            .map(|d| Found {
                class: detector.classes()[d.class].clone(),
                score: d.score,
                x0: d.x0 as f64,
                y0: d.y0 as f64,
                x1: d.x1 as f64,
                y1: d.y1 as f64,
            })
            .collect(),
    )
}

/// Load → preprocess → layout and symbols (PLAN.md §3) for every page of
/// `inputs`, read as consecutive pages in the order given. `on_page` is
/// called as each page is done.
pub fn recognize(
    inputs: &[PathBuf],
    mut on_page: impl FnMut(usize, &RecognizedPage),
) -> Result<Vec<RecognizedPage>, transcribr_input::InputError> {
    let mut pages = Vec::new();
    // Per page, its layout read exactly from the PDF's drawing, where
    // it draws music glyphs.
    let mut exact: Vec<Option<PageLayout>> = Vec::new();
    for input in inputs {
        let loaded = transcribr_input::load_pages(input)?;
        let mut read = vector_layouts(input);
        read.resize(loaded.len(), None);
        exact.extend(read);
        pages.extend(loaded);
    }
    let mut recognized = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        if let Some(layout) = exact[index].take() {
            let page = RecognizedPage {
                image: page.gray.clone(),
                display: page.gray.clone(),
                layout,
                dpi: page.dpi,
                angle: 0.0,
                exact: true,
            };
            on_page(index, &page);
            recognized.push(page);
            continue;
        }
        let binary = transcribr_input::preprocess::binarize_sauvola(&page.gray, 25, 0.2);
        let (deskewed, angle) = transcribr_input::preprocess::deskew(&binary);
        let image = transcribr_input::preprocess::denoise(&deskewed);
        let display = transcribr_input::preprocess::straighten(&page.gray, angle);
        let found = learned_symbols(&display);
        let layout = transcribr_omr::analyze_page_with(&image, found.as_deref());
        let page = RecognizedPage {
            image,
            display,
            layout,
            dpi: page.dpi,
            angle,
            exact: false,
        };
        on_page(index, &page);
        recognized.push(page);
    }
    Ok(recognized)
}

/// The review session for recognized pages, with no instrument set and
/// the bars that surely play the same linked ([`Session::link_lookalikes`]).
pub fn session(pages: &[RecognizedPage]) -> Session {
    let raw: Vec<_> = pages.iter().map(|p| p.layout.to_raw_page()).collect();
    let mut session = Session::from_pages(&raw);
    session.link_lookalikes();
    session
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
    Some(snippet(session, part, measure, reading, false).musicxml)
}

/// [`reading_musicxml`] for a reading written by hand, which isn't in
/// the session yet: an error if it doesn't fit the measure or can't be
/// written. A tie into it from the measure before is shown by writing
/// that measure first.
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
    let written = snippet(session, part, measure, reading.clone(), true);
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
/// would write it. With `tied_in`, a tie from the measure before that
/// lands in it is shown too, by writing that measure first.
fn snippet(
    session: &Session,
    part: usize,
    measure: usize,
    reading: Reading,
    tied_in: bool,
) -> transcribr_musicxml::Verified {
    let source = &session.parts[part];
    let in_force = |at: usize| {
        let mut a = Attributes::default();
        for earlier in &source.measures[..=at] {
            let e = earlier.attributes;
            a.clef = e.clef.or(a.clef);
            a.key = e.key.or(a.key);
            a.time = e.time.or(a.time);
        }
        a
    };
    let alone = |at: usize, reading: Reading, attributes: Attributes| {
        let mut one = source.measures[at].clone();
        one.attributes = attributes;
        one.new_system = false;
        one.count = 1;
        one.multi_rest = false;
        one.readings = vec![reading];
        one.chosen = 0;
        one.same_as = None;
        // Shown as a candidate, not as something to review.
        one.reviewed = true;
        one
    };
    let score = |measures| {
        Session {
            parts: vec![transcribr_sanitize::SessionPart {
                name: String::new(),
                measures,
            }],
            instrument: None,
        }
        .score()
    };
    if tied_in && measure > 0 {
        let before = alone(
            measure - 1,
            source.reading(measure - 1).clone(),
            in_force(measure - 1),
        );
        let this = alone(
            measure,
            reading.clone(),
            source.measures[measure].attributes,
        );
        let both = score(vec![before, this]);
        let lands = both.parts()[0].measures()[1].voices().iter().any(|v| {
            v.events().first().is_some_and(|e| match e {
                transcribr_ir::Event::Chord { notes, .. } => {
                    notes.iter().any(|h| h.tie_stop.is_some())
                }
                transcribr_ir::Event::Rest { .. } => false,
            })
        });
        let written = transcribr_musicxml::write_verified(&both);
        if lands && !written.fell_back_to_skeleton {
            return written;
        }
    }
    transcribr_musicxml::write_verified(&score(vec![alone(measure, reading, in_force(measure))]))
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
            cross: false,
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
    fn a_draft_shows_a_tie_into_it_with_the_measure_before() {
        use transcribr_sanitize::{Fraction, ReadingEvent};
        let session = Session::from_pages(&[page()]);
        let Some(ReadingEvent::Notes { pitches, tied, .. }) =
            session.parts[0].reading(0).voices[0].events.last().cloned()
        else {
            panic!("the first measure ends with a note");
        };
        assert!(!tied.is_empty());
        let half = |pitches| ReadingEvent::Notes {
            duration: Fraction { num: 1, den: 2 },
            pitches,
            tied: Vec::new(),
            slash: false,
            cross: false,
        };
        let mut reading = session.parts[0].measures[1].readings[0].clone();
        reading.voices[0].events = vec![half(pitches.clone()), half(pitches)];
        reading.voices[0].tuplets.clear();
        let xml = draft_musicxml(&session, 0, 1, &reading).unwrap();
        assert_eq!(xml.matches("<measure ").count(), 2, "{xml}");
        assert!(xml.contains(r#"<tied type="stop"/>"#), "{xml}");

        // Where nothing is tied in, the measure alone.
        let reading = session.parts[0].measures[2].readings[0].clone();
        let xml = draft_musicxml(&session, 0, 2, &reading).unwrap();
        assert_eq!(xml.matches("<measure ").count(), 1, "{xml}");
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
