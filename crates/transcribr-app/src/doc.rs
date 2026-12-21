//! The open document: what was read from the input files, the review
//! session, and the page images its measure boxes refer to. Nothing
//! here knows about the window.

use std::io::Cursor;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use transcribr_pipeline::compare::Outline;
use transcribr_pipeline::{Instrument, RecognizedPage};
use transcribr_sanitize::{
    Bar, BarMarkings, ChoiceError, Marking, RawPage, Reading, Session, Structure,
};

use crate::work::{Place, Step};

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
    /// Where someone was in the review when they left it.
    pub place: Option<Place>,
    /// The bars have been changed since the session was built from them.
    pub stale: bool,
    /// Its file holds other parts too: this one starts on this page of it
    /// (counting from 0).
    pub first_page: Option<usize>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PageSize {
    pub width: u32,
    pub height: u32,
}

/// What the window is told about a newly opened document.
#[derive(Serialize)]
pub struct Opened {
    pub pages: Vec<PageSize>,
    pub session: Session,
    pub flagged: Vec<(usize, usize)>,
    pub structure: Structure,
    pub bars_checked: bool,
    /// Instruments to choose from, for a single-part sheet (empty for a
    /// full score, whose parts aren't named yet).
    pub instruments: Vec<&'static str>,
    pub instrument_picked: bool,
    /// Where to go on, in a part left earlier.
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
            stale: false,
            first_page: None,
        }
    }

    pub fn opened(&self) -> Opened {
        Opened {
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

    /// The first input's file name, without its extension, and if the
    /// file holds other parts too, which this is: its instrument, or
    /// else its pages.
    pub fn title(&self) -> String {
        let file = self
            .inputs
            .first()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "score".to_string());
        match (self.first_page, &self.session.instrument) {
            (None, _) => file,
            (Some(_), Some(instrument)) => format!("{file} - {instrument}"),
            (Some(first), None) => {
                let last = first + self.pages.len();
                if last == first + 1 {
                    format!("{file} - page {last}")
                } else {
                    format!("{file} - pages {}–{last}", first + 1)
                }
            }
        }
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
        self.stale = false;
    }

    /// Takes the bars as they are while still being checked: they are
    /// there to go on with later, and other parts are compared with them.
    /// Returns whether they are others than before.
    pub fn keep_bars(&mut self, structure: Structure) -> bool {
        let changed = structure != self.structure;
        if changed {
            self.structure = structure;
            self.bars_checked = false;
            self.stale = true;
        }
        changed
    }

    /// Bars changed but not finished with still count when the score is
    /// written.
    fn refresh(&mut self) {
        if self.stale {
            let checked = self.bars_checked;
            self.set_structure(self.structure.clone());
            self.bars_checked = checked;
        }
    }

    /// The bars have been checked and the notes read into them.
    pub fn bars_checked(&self) -> bool {
        self.bars_checked
    }

    /// The part as it compares with others.
    pub fn outline(&self) -> Outline {
        let instrument = self
            .session
            .instrument
            .as_deref()
            .and_then(transcribr_pipeline::instrument::parse);
        Outline::of(&self.raw, &self.structure, instrument)
    }

    /// Adds the pages of `next` after this document's own: the same part
    /// goes on in them. What was checked in either has to be checked
    /// again.
    pub fn append(&mut self, next: Doc) {
        let first = self.raw.len();
        let mut added = next.structure;
        // On its own, its first bar had to state a time and key even if
        // the page doesn't: here they go on from before.
        let read = Structure::of(&next.raw);
        if let (Some(bar), Some(read)) = (first_bar(&mut added), first_bar(&mut read.clone())) {
            let measures: Vec<_> = next
                .raw
                .iter()
                .find_map(|p| p.systems.first())
                .iter()
                .flat_map(|s| &s.staves)
                .map(|s| s.measures.first())
                .collect();
            let unread = |k: usize| {
                measures
                    .get(k)
                    .copied()
                    .flatten()
                    .is_none_or(|m| m.key.is_none())
            };
            if bar.time == read.time && measures.iter().flatten().all(|m| m.time.is_none()) {
                bar.time = None;
            }
            for (k, key) in bar.keys.iter_mut().enumerate() {
                if *key == read.keys.get(k).copied().flatten() && unread(k) {
                    *key = None;
                }
            }
        }
        self.inputs.extend(next.inputs);
        self.raw.extend(next.raw);
        self.pages.extend(next.pages);
        self.sizes.extend(next.sizes);
        for system in &mut added.systems {
            system.page += first;
        }
        self.structure.systems.extend(added.systems);
        self.refresh_from_bars();
    }

    /// Takes the pages from `page` on (counting from 0) out of this
    /// document, as a part of their own. Both keep their bars, and what
    /// was checked in them.
    pub fn split_off(&mut self, page: usize) -> Result<Doc, String> {
        if page == 0 || page >= self.raw.len() {
            return Err("a part has to keep at least one page".into());
        }
        let raw = self.raw.split_off(page);
        let pages = self.pages.split_off(page);
        let sizes = self.sizes.split_off(page);
        let (mut systems, own): (Vec<_>, Vec<_>) = std::mem::take(&mut self.structure.systems)
            .into_iter()
            .partition(|s| s.page >= page);
        self.structure.systems = own;
        for system in &mut systems {
            system.page -= page;
        }
        let mut structure = Structure { systems };
        // Its first bar states the time, key and clef: as read for it on
        // its own where it didn't change before, else as they were.
        let (mut time, mut keys, mut clefs) = (None, Vec::new(), Vec::new());
        for bar in self.structure.systems.iter().flat_map(|s| &s.bars) {
            time = bar.time.or(time);
            keys.resize(keys.len().max(bar.keys.len()), None);
            for (k, key) in bar.keys.iter().enumerate() {
                keys[k] = key.or(keys[k]);
            }
            clefs.resize(clefs.len().max(bar.clefs.len()), None);
            for (k, clef) in bar.clefs.iter().enumerate() {
                clefs[k] = clef.or(clefs[k]);
            }
        }
        let read = Structure::of(&raw);
        if let Some(read) = read.systems.first().and_then(|s| s.bars.first()) {
            time = read.time.or(time);
            for (k, key) in read.keys.iter().enumerate() {
                keys.resize(keys.len().max(k + 1), None);
                keys[k] = key.or(keys[k]);
            }
            for (k, clef) in read.clefs.iter().enumerate() {
                clefs.resize(clefs.len().max(k + 1), None);
                clefs[k] = clef.or(clefs[k]);
            }
        }
        if let Some(bar) = first_bar(&mut structure) {
            bar.time = bar.time.or(time).or(Some((4, 4)));
            let staves = bar.keys.len().max(keys.len());
            bar.keys.resize(staves, None);
            for (k, key) in bar.keys.iter_mut().enumerate() {
                *key = key.or(keys.get(k).copied().flatten()).or(Some(0));
            }
            if !bar.clefs.is_empty() || !clefs.is_empty() {
                bar.clefs.resize(bar.clefs.len().max(clefs.len()), None);
                for (k, clef) in bar.clefs.iter_mut().enumerate() {
                    *clef = clef.or(clefs.get(k).copied().flatten());
                }
            }
        }
        // The choices made: as if they were made in its own pages.
        let mut before = self.session.clone();
        for measure in before.parts.iter_mut().flat_map(|p| &mut p.measures) {
            measure.location = measure.location.and_then(|mut at| {
                at.page = at.page.checked_sub(page)?;
                Some(at)
            });
        }
        let mut rest = Doc {
            inputs: self.inputs.clone(),
            raw,
            structure,
            bars_checked: self.bars_checked,
            session: before,
            pages,
            sizes,
            instrument_picked: false,
            place: None,
            stale: true,
            first_page: Some(self.first_page.unwrap_or(0) + page),
        };
        rest.refresh();
        // Played on something else, most likely.
        rest.session.instrument = None;
        self.first_page = self.first_page.or(Some(0));
        self.stale = true;
        self.refresh();
        Ok(rest)
    }

    fn refresh_from_bars(&mut self) {
        // The bars are to be checked again, from the start.
        self.place = self.place.map(|_| Place {
            step: Step::Bars,
            selected: None,
        });
        self.stale = true;
        self.bars_checked = false;
        self.refresh();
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
    /// `.mxl` if `mxl` is set.
    pub fn write(&mut self, mxl: bool) -> transcribr_pipeline::Written {
        self.refresh();
        let (score, _) = transcribr_pipeline::output_score(&self.session);
        transcribr_pipeline::write(&score, mxl)
    }
}

fn first_bar(structure: &mut Structure) -> Option<&mut Bar> {
    structure
        .systems
        .iter_mut()
        .find_map(|s| s.bars.first_mut())
}

fn png(image: &image::GrayImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encoding a PNG in memory can't fail");
    bytes
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use transcribr_sanitize::{Bounds, RawMeasure, RawStaff, RawSystem};

    pub(crate) fn blank_page() -> RecognizedPage {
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
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        let opened = doc.opened();
        assert_eq!(doc.title(), "All of Me - Tenor Saxophone");
        assert_eq!(opened.pages[0].width, 200);
        assert_eq!(&doc.pages[0][1..4], b"PNG");
        let written = doc.write(false);
        assert!(written.bytes.starts_with(b"<?xml"));
        let mxl = doc.write(true);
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
        let xml = String::from_utf8(doc.write(false).bytes).unwrap();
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
        let tenor = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(tenor.contains("<octave-change>-1</octave-change>"));

        assert_eq!(
            doc.set_instrument(Some("alto sax")),
            Ok(Some("Alto Saxophone"))
        );
        let alto = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(alto.contains("<part-name>Alto Saxophone</part-name>"));
        assert!(alto.contains("<chromatic>-9</chromatic>"));

        assert_eq!(doc.set_instrument(None), Ok(None));
        let plain = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(!plain.contains("<transpose>"));
        assert!(doc.set_instrument(Some("kazoo")).is_err());
    }

    #[test]
    fn joined_pages_go_on_in_the_time_and_key_before_them() {
        // One bar on a page of its own, stating what is given.
        let page = |key, time| {
            let measure = RawMeasure {
                bounds: Some(Bounds {
                    x0: 0,
                    y0: 20,
                    x1: 99,
                    y1: 60,
                }),
                key,
                time,
                ..RawMeasure::default()
            };
            let staff = RawStaff {
                measures: vec![measure],
            };
            let mut doc = Doc::new(vec![PathBuf::from("/x/a.pdf")], &[blank_page()]);
            doc.raw = vec![RawPage {
                systems: vec![RawSystem {
                    staves: vec![staff],
                }],
            }];
            doc.structure = Structure::of(&doc.raw);
            doc
        };
        let mut doc = page(Some(2), Some((3, 4)));
        doc.append(page(None, None));
        doc.append(page(Some(-1), None));
        let bars: Vec<&Bar> = doc.structure.systems.iter().flat_map(|s| &s.bars).collect();
        let times: Vec<_> = bars.iter().map(|b| b.time).collect();
        assert_eq!(times, [Some((3, 4)), None, None]);
        let keys: Vec<_> = bars.iter().map(|b| b.keys[0]).collect();
        assert_eq!(keys, [Some(2), None, Some(-1)]);
        assert_eq!(doc.session.parts[0].measures.len(), 3);
    }
}
