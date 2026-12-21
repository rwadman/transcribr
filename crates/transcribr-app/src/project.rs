//! Work in progress as a file (`.transcribr`), to go on with later: a
//! zip of `work.json` and the page images. It holds everything the open
//! document does, so the sheet it came from isn't needed again, and
//! nothing is recognized anew.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use transcribr_sanitize::{RawPage, Session, Structure};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::doc::{Doc, PageSize};

pub const EXTENSION: &str = "transcribr";

/// Raised when an older app could no longer make sense of the file.
const VERSION: u32 = 1;

/// The review step someone was at, and what they had selected there:
/// (line, bar) in the bars step, (part, measure) in the notes step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub step: Step,
    pub selected: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Bars,
    Notes,
}

#[derive(Serialize, Deserialize)]
struct Work {
    version: u32,
    inputs: Vec<PathBuf>,
    pages: Vec<PageSize>,
    raw: Vec<RawPage>,
    structure: Structure,
    bars_checked: bool,
    session: Session,
    instrument_picked: bool,
    place: Option<Place>,
}

/// Read before the rest, which another version may have changed.
#[derive(Deserialize)]
struct Version {
    version: u32,
}

/// Whether `path` is saved work rather than a sheet, by its name or, if
/// it was given another, by being a zip file.
pub fn is_project(path: &Path) -> bool {
    let mut magic = [0; 4];
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
        || File::open(path).is_ok_and(|mut f| f.read_exact(&mut magic).is_ok())
            && magic == *b"PK\x03\x04"
}

/// Saves `doc` to `path`. An earlier save there stays whole until the
/// new one is.
pub fn save(doc: &Doc, path: &Path) -> Result<(), String> {
    let error = |e: String| format!("couldn't save {}: {e}", path.display());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    let written = File::create(&part)
        .map_err(|e| e.to_string())
        .and_then(|file| write(doc, file))
        .and_then(|file| file.sync_all().map_err(|e| e.to_string()))
        .and_then(|()| std::fs::rename(&part, path).map_err(|e| e.to_string()));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(error)
}

fn write<W: Write + Seek>(doc: &Doc, to: W) -> Result<W, String> {
    let work = Work {
        version: VERSION,
        inputs: doc.inputs.clone(),
        pages: doc.sizes.clone(),
        raw: doc.raw.clone(),
        structure: doc.structure.clone(),
        bars_checked: doc.bars_checked,
        session: doc.session.clone(),
        instrument_picked: doc.instrument_picked,
        place: doc.place,
    };
    let json = serde_json::to_vec(&work).map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(to);
    let options = SimpleFileOptions::default();
    let deflated = options.compression_method(CompressionMethod::Deflated);
    zip.start_file("work.json", deflated)
        .map_err(|e| e.to_string())?;
    zip.write_all(&json).map_err(|e| e.to_string())?;
    // A PNG is compressed already.
    let stored = options.compression_method(CompressionMethod::Stored);
    for (i, png) in doc.pages.iter().enumerate() {
        zip.start_file(page_name(i), stored)
            .map_err(|e| e.to_string())?;
        zip.write_all(png).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())
}

/// Opens work saved at `path`.
pub fn load(path: &Path) -> Result<Doc, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut doc = read(file)?;
    doc.project = Some(path.to_path_buf());
    Ok(doc)
}

fn read<R: Read + Seek>(from: R) -> Result<Doc, String> {
    let damaged = |e: String| format!("it isn't work saved by transcribr, or is damaged ({e})");
    let mut zip = ZipArchive::new(from).map_err(|e| damaged(e.to_string()))?;
    let mut entry = |name: &str| -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        zip.by_name(name)
            .map_err(|e| damaged(format!("{name}: {e}")))?
            .read_to_end(&mut bytes)
            .map_err(|e| damaged(format!("{name}: {e}")))?;
        Ok(bytes)
    };
    let json = entry("work.json")?;
    let Version { version } = serde_json::from_slice(&json).map_err(|e| damaged(e.to_string()))?;
    if version > VERSION {
        return Err("it was saved by a newer version of transcribr".into());
    }
    let work: Work = serde_json::from_slice(&json).map_err(|e| damaged(e.to_string()))?;
    let count = work.pages.len();
    let measures = work.session.parts.iter().flat_map(|p| &p.measures);
    if count == 0
        || work.raw.len() != count
        || work.structure.systems.iter().any(|s| s.page >= count)
        || measures.flat_map(|m| m.location).any(|l| l.page >= count)
    {
        return Err(damaged("its pages don't match its music".into()));
    }
    let pages = (0..count)
        .map(|i| entry(&page_name(i)))
        .collect::<Result<_, _>>()?;
    Ok(Doc {
        inputs: work.inputs,
        raw: work.raw,
        structure: work.structure,
        bars_checked: work.bars_checked,
        session: work.session,
        pages,
        sizes: work.pages,
        instrument_picked: work.instrument_picked,
        place: work.place,
        project: None,
        saved: None,
        saved_is_current: false,
    })
}

fn page_name(index: usize) -> String {
    format!("pages/{}.png", index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use transcribr_sanitize::{
        Fraction, Marking, MarkingKind, RawEvent, RawEventKind, RawHead, RawMeasure, RawStaff,
        RawSystem,
    };

    /// Two bars of four quarters, with costs that aren't round numbers,
    /// placed on one page.
    fn doc() -> Doc {
        let bar = |i: u32| RawMeasure {
            bounds: Some(transcribr_sanitize::Bounds {
                x0: 100 * i,
                y0: 20,
                x1: 100 * i + 99,
                y1: 60,
            }),
            uncertain: true,
            events: (0..4)
                .map(|n| RawEvent {
                    kind: RawEventKind::Notes(vec![RawHead::plain(n + i as i32)]),
                    durations: vec![
                        (transcribr_ir::Rational::new(1, 4), 0.1 + 0.2 / 3.0),
                        (transcribr_ir::Rational::new(1, 8), 1.0 / 3.0),
                    ],
                    tuplet: None,
                    voice: None,
                    x: 100 * i + 10 + 20 * n as u32,
                })
                .collect(),
            ..RawMeasure::default()
        };
        let raw = vec![RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![bar(0), bar(1)],
                }],
            }],
        }];
        Doc {
            inputs: vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            structure: Structure::of(&raw),
            bars_checked: false,
            session: Session::from_pages(&raw),
            raw,
            pages: vec![b"\x89PNG page".to_vec()],
            sizes: vec![PageSize {
                width: 200,
                height: 100,
            }],
            instrument_picked: false,
            place: None,
            project: None,
            saved: None,
            saved_is_current: false,
        }
    }

    /// An "f" set by hand at the start of a bar.
    fn forte() -> Marking {
        Marking {
            offset: Fraction { num: 0, den: 1 },
            below: true,
            kind: MarkingKind::Dynamic { text: "f".into() },
        }
    }

    fn saved(doc: &Doc) -> Vec<u8> {
        write(doc, Cursor::new(Vec::new())).unwrap().into_inner()
    }

    /// A project file with this `work.json` and one page.
    fn with_json(json: &str) -> Cursor<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [("work.json", json.as_bytes()), ("pages/1.png", b"")] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let mut file = zip.finish().unwrap();
        file.set_position(0);
        file
    }

    #[test]
    fn saved_work_opens_as_it_was() {
        let mut before = doc();
        before.set_instrument(Some("alto sax")).unwrap();
        before.choose(0, 1, 1).unwrap();
        before.set_markings(0, 1, &[forte()]).unwrap();
        before.place = Some(Place {
            step: Step::Notes,
            selected: Some((0, 1)),
        });
        let after = read(Cursor::new(saved(&before))).unwrap();
        assert_eq!(
            serde_json::to_string(&after.opened()).unwrap(),
            serde_json::to_string(&before.opened()).unwrap()
        );
        assert_eq!(after.pages, before.pages);
        let path = Path::new("a.musicxml");
        assert_eq!(after.write(path).bytes, before.write(path).bytes);
    }

    #[test]
    fn the_bars_can_still_be_corrected_without_losing_choices() {
        let mut before = doc();
        before.set_structure(before.structure.clone());
        before.choose(0, 1, 1).unwrap();
        before.set_markings(0, 1, &[forte()]).unwrap();
        let mut after = read(Cursor::new(saved(&before))).unwrap();
        let mut structure = after.structure.clone();
        structure.systems[0].bars[0].x1 -= 5;
        after.set_structure(structure);
        let kept = &after.session.parts[0].measures[1];
        assert!(kept.reviewed);
        assert_eq!(kept.chosen, 1);
        assert_eq!(after.session.markings(0, 1).unwrap().markings, [forte()]);
    }

    #[test]
    fn saving_replaces_the_earlier_save_and_leaves_nothing_else() {
        let dir = std::env::temp_dir().join(format!("transcribr-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("work.transcribr");
        let mut doc = doc();
        save(&doc, &path).unwrap();
        doc.choose(0, 0, 1).unwrap();
        save(&doc, &path).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.session, doc.session);
        assert_eq!(loaded.project.as_deref(), Some(path.as_path()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // Recognized for what it is under another name; a PDF isn't it.
        let renamed = dir.join("work.zip");
        std::fs::rename(&path, &renamed).unwrap();
        assert!(is_project(&renamed));
        let pdf = dir.join("sheet.pdf");
        std::fs::write(&pdf, b"%PDF-1.7").unwrap();
        assert!(!is_project(&pdf));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_that_cannot_be_used_are_refused() {
        let error = |file| read(file).err().unwrap();
        assert!(error(Cursor::new(b"nonsense".to_vec())).contains("damaged"));
        assert!(error(with_json("{}")).contains("damaged"));
        assert!(error(with_json(r#"{"version": 2}"#)).contains("newer version"));

        let mut misplaced = doc();
        misplaced.structure.systems[0].page = 7;
        assert!(error(Cursor::new(saved(&misplaced))).contains("damaged"));
        let mut cut = saved(&doc());
        cut.truncate(cut.len() / 2);
        assert!(error(Cursor::new(cut)).contains("damaged"));
    }
}
