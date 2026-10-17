//! The open document: what was read from the input files, the review
//! session, and the page images its measure boxes refer to. Nothing
//! here knows about the window.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::Serialize;
use transcribr_pipeline::{Instrument, RecognizedPage};
use transcribr_sanitize::{ChoiceError, Session};

pub struct Doc {
    pub inputs: Vec<PathBuf>,
    pub session: Session,
    /// Each page as PNG: the deskewed image the measure boxes are in.
    pub pages: Vec<Vec<u8>>,
    sizes: Vec<PageSize>,
    instrument: Option<Instrument>,
    /// Where the score was last saved.
    pub saved: Option<PathBuf>,
    /// No reading has been chosen since it was saved.
    pub saved_is_current: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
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
    pub instrument: Option<&'static str>,
}

impl Doc {
    pub fn new(inputs: Vec<PathBuf>, recognized: &[RecognizedPage]) -> Doc {
        let session = transcribr_pipeline::session(recognized);
        let instrument = transcribr_pipeline::instrument_for(None, &inputs).unwrap_or(None);
        let pages = recognized.iter().map(|p| png(&p.image)).collect();
        let sizes = recognized
            .iter()
            .map(|p| PageSize {
                width: p.image.width(),
                height: p.image.height(),
            })
            .collect();
        Doc {
            inputs,
            session,
            pages,
            sizes,
            instrument,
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
            instrument: self.output_instrument().map(|i| i.name),
        }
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

    fn output_instrument(&self) -> Option<Instrument> {
        transcribr_pipeline::output_score(&self.session, self.instrument, false).1
    }

    /// The score with the choices made, written and verified, as
    /// `.mxl` if `path` says so.
    pub fn write(&self, path: &Path) -> transcribr_pipeline::Written {
        let (score, _) = transcribr_pipeline::output_score(&self.session, self.instrument, false);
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
            image,
            layout,
            dpi: 300.0,
            angle: 0.0,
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
}
