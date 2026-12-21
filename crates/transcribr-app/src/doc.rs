//! The open document: what was read from the input files, the review
//! session, and the page images its measure boxes refer to. Nothing
//! here knows about the window.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use transcribr_pipeline::{Instrument, RecognizedPage};
use transcribr_sanitize::{
    BarMarkings, ChoiceError, Marking, RawPage, Reading, Session, Structure,
};

use crate::project::Place;

pub struct Doc {
    pub inputs: Vec<PathBuf>,
    /// What recognition read, which the session is built from.
    pub raw: Vec<RawPage>,
    /// The bars, as recognized or as last corrected.
    pub structure: Structure,
    /// The bars have been checked: the session is built from them.
    pub bars_checked: bool,
    pub session: Session,
    /// Each page as PNG: the scan, straightened as recognition
    /// straightened it, so the measure boxes fit it.
    pub pages: Vec<Vec<u8>>,
    pub sizes: Vec<PageSize>,
    /// The instrument was picked by hand rather than guessed.
    pub instrument_picked: bool,
    /// Where someone was in the review when they saved their work.
    pub place: Option<Place>,
    /// The file their work was last saved to or opened from.
    pub project: Option<PathBuf>,
    /// Where the score was last saved.
    pub saved: Option<PathBuf>,
    /// No reading has been chosen since it was saved.
    pub saved_is_current: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PageSize {
    pub width: u32,
    pub height: u32,
}

/// What the window is told about a newly opened document.
#[derive(Serialize)]
pub struct Opened {
    pub title: String,
    pub pages: Vec<PageSize>,
    pub session: Session,
    pub flagged: Vec<(usize, usize)>,
    pub structure: Structure,
    pub bars_checked: bool,
    /// Instruments to choose from, for a single-part sheet (empty for a
    /// full score, whose parts aren't named yet).
    pub instruments: Vec<&'static str>,
    pub instrument_picked: bool,
    /// Where to go on, in work saved earlier.
    pub place: Option<Place>,
}

impl Doc {
    pub fn new(inputs: Vec<PathBuf>, recognized: &[RecognizedPage]) -> Doc {
        let raw: Vec<RawPage> = recognized.iter().map(|p| p.layout.to_raw_page()).collect();
        let structure = Structure::of(&raw);
        let mut session = Session::from_pages(&raw);
        session.link_lookalikes();
        session.instrument =
            transcribr_pipeline::guess_instrument(&session, &inputs).map(|i| i.name.to_string());
        let pages = recognized.iter().map(|p| png(&p.display)).collect();
        let sizes = recognized
            .iter()
            .map(|p| PageSize {
                width: p.image.width(),
                height: p.image.height(),
            })
            .collect();
        Doc {
            inputs,
            raw,
            structure,
            bars_checked: false,
            session,
            pages,
            sizes,
            instrument_picked: false,
            place: None,
            project: None,
            saved: None,
            saved_is_current: false,
        }
    }

    pub fn opened(&self) -> Opened {
        Opened {
            title: self.title(),
            pages: self.sizes.clone(),
            session: self.session.clone(),
            flagged: self.session.flagged(),
            structure: self.structure.clone(),
            bars_checked: self.bars_checked,
            instruments: if self.session.parts.len() == 1 {
                transcribr_pipeline::instrument::names().collect()
            } else {
                Vec::new()
            },
            instrument_picked: self.instrument_picked,
            place: self.place,
        }
    }

    /// The folder to offer for saving in: the sheet's, or if that is
    /// gone, the saved work's.
    pub fn folder(&self) -> Option<PathBuf> {
        let files = self.inputs.first().into_iter().chain(&self.project);
        files
            .filter_map(|f| f.parent())
            .find(|dir| dir.is_dir())
            .map(PathBuf::from)
    }

    /// The first input's file name, without its extension.
    pub fn title(&self) -> String {
        self.inputs
            .first()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "score".to_string())
    }

    pub fn choose(
        &mut self,
        part: usize,
        measure: usize,
        reading: usize,
    ) -> Result<Vec<(usize, usize)>, ChoiceError> {
        self.session.choose(part, measure, reading)?;
        Ok(self.session.flagged())
    }

    /// Rebuilds the session from the bars as checked, keeping the
    /// choices made in measures that haven't changed.
    pub fn set_structure(&mut self, structure: Structure) {
        let mut session = Session::from_pages(&structure.apply(&self.raw));
        session.keep_choices(&self.session);
        session.link_lookalikes();
        session.instrument = self.session.instrument.take();
        self.session = session;
        self.structure = structure;
        self.bars_checked = true;
    }

    /// Takes a reading written by hand; returns its index and the
    /// measures still flagged.
    pub fn edit(
        &mut self,
        part: usize,
        measure: usize,
        reading: Reading,
    ) -> Result<(usize, Vec<(usize, usize)>), ChoiceError> {
        let index = transcribr_pipeline::edit(&mut self.session, part, measure, reading)?;
        Ok((index, self.session.flagged()))
    }

    /// Replaces a measure's dynamics, hairpins and text; returns them as
    /// they now are.
    pub fn set_markings(
        &mut self,
        part: usize,
        measure: usize,
        markings: &[Marking],
    ) -> Result<BarMarkings, ChoiceError> {
        transcribr_pipeline::set_markings(&mut self.session, part, measure, markings)?;
        self.session.markings(part, measure)
    }

    /// Sets what the part is played on (`None`: unnamed, concert pitch).
    /// Returns the instrument's name as stored.
    pub fn set_instrument(&mut self, name: Option<&str>) -> Result<Option<&'static str>, String> {
        let instrument: Option<Instrument> = match name {
            Some(name) => Some(
                transcribr_pipeline::instrument::parse(name)
                    .ok_or_else(|| format!("unknown instrument {name:?}"))?,
            ),
            None => None,
        };
        self.session.instrument = instrument.map(|i| i.name.to_string());
        self.instrument_picked = true;
        Ok(instrument.map(|i| i.name))
    }

    /// The score with the choices made, written and verified, as
    /// `.mxl` if `path` says so.
    pub fn write(&self, path: &Path) -> transcribr_pipeline::Written {
        let (score, _) = transcribr_pipeline::output_score(&self.session);
        transcribr_pipeline::write(&score, transcribr_pipeline::is_mxl(path))
    }
}

fn png(image: &image::GrayImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encoding a PNG in memory can't fail");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_page() -> RecognizedPage {
        let image = image::GrayImage::from_pixel(200, 100, image::Luma([255]));
        let layout = transcribr_omr::analyze_page(&image);
        RecognizedPage {
            display: image.clone(),
            image,
            layout,
            dpi: 300.0,
            angle: 0.0,
            exact: false,
        }
    }

    #[test]
    fn a_blank_page_opens_and_writes() {
        let doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        let opened = doc.opened();
        assert_eq!(opened.title, "All of Me - Tenor Saxophone");
        assert_eq!(opened.pages[0].width, 200);
        assert_eq!(&doc.pages[0][1..4], b"PNG");
        let written = doc.write(Path::new("out.musicxml"));
        assert!(written.bytes.starts_with(b"<?xml"));
        let mxl = doc.write(Path::new("out.mxl"));
        assert!(mxl.bytes.starts_with(b"PK"));
        // The session must reach the window as JSON.
        assert!(serde_json::to_string(&opened).is_ok());
    }

    #[test]
    fn markings_are_set_and_written() {
        let mut doc = Doc::new(vec![PathBuf::from("/x/a.pdf")], &[blank_page()]);
        // As the window sends them.
        let markings: Vec<Marking> = serde_json::from_str(
            r#"[{"kind": "dynamic", "text": "mf", "offset": {"num": 1, "den": 4}, "below": true},
                {"kind": "hairpin", "crescendo": true, "offset": {"num": 1, "den": 2},
                 "to_measure": 0, "to": {"num": 1, "den": 1}, "below": true}]"#,
        )
        .unwrap();
        let now = doc.set_markings(0, 0, &markings).unwrap();
        assert_eq!(now.markings, markings);
        let xml = String::from_utf8(doc.write(Path::new("a.musicxml")).bytes).unwrap();
        assert!(xml.contains("<mf/>") && xml.contains(r#"type="crescendo""#));
        assert!(doc.set_markings(0, 7, &markings).is_err());
    }

    #[test]
    fn checked_bars_rebuild_the_session() {
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        assert!(!doc.opened().bars_checked);
        let structure = doc.opened().structure;
        doc.set_structure(structure.clone());
        let opened = doc.opened();
        assert!(opened.bars_checked);
        assert_eq!(opened.structure, structure);
        assert_eq!(doc.session.instrument.as_deref(), Some("Tenor Saxophone"));
    }

    #[test]
    fn the_instrument_is_guessed_and_can_be_changed() {
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        assert_eq!(doc.session.instrument.as_deref(), Some("Tenor Saxophone"));
        let tenor = String::from_utf8(doc.write(Path::new("a.musicxml")).bytes).unwrap();
        assert!(tenor.contains("<octave-change>-1</octave-change>"));

        assert_eq!(
            doc.set_instrument(Some("alto sax")),
            Ok(Some("Alto Saxophone"))
        );
        let alto = String::from_utf8(doc.write(Path::new("a.musicxml")).bytes).unwrap();
        assert!(alto.contains("<part-name>Alto Saxophone</part-name>"));
        assert!(alto.contains("<chromatic>-9</chromatic>"));

        assert_eq!(doc.set_instrument(None), Ok(None));
        let plain = String::from_utf8(doc.write(Path::new("a.musicxml")).bytes).unwrap();
        assert!(!plain.contains("<transpose>"));
        assert!(doc.set_instrument(Some("kazoo")).is_err());
    }
}
