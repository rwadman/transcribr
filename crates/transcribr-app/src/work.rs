//! Work in progress as a file (`.transcribr`), to go on with later: a
//! zip of `work.json` and the page images. It holds everything the open
//! score does, so the sheets it came from aren't needed again, and
//! nothing is recognized anew.
//!
//! Work on one part is written as before there could be several, so that
//! older versions of the app can still open it.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use transcribr_pipeline::Adjust;
use transcribr_sanitize::{RawPage, Reread, Session, Structure, SystemBars};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::doc::{next_id, Doc, PageSize};
use crate::project::{Making, Project};

pub const EXTENSION: &str = "transcribr";

/// The version of a file with one part, and with several. Raised when an
/// older app could no longer make sense of the file.
const ONE_PART: u32 = 1;
const PARTS: u32 = 2;
/// Added to either if some lines leave out the staves of some parts, which
/// older versions would give to the wrong ones.
const LEFT_OUT: u32 = 2;
/// Added if recognized lines or staves were taken out or put together
/// otherwise, or staves have barlines of their own, which older versions
/// would undo.
const REGROUPED: u32 = 4;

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

/// One part: all of `work.json`, but for the version, if it is the only
/// one.
#[derive(Serialize, Deserialize)]
struct Part {
    inputs: Vec<PathBuf>,
    pages: Vec<PageSize>,
    raw: Vec<RawPage>,
    /// Which pages were read exactly. Older versions of the app don't say:
    /// they are taken to be, so that good notes aren't read again worse.
    #[serde(default)]
    exact: Vec<bool>,
    /// The bars read again, so that they needn't be once more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reread: Vec<Reread>,
    structure: Structure,
    bars_checked: bool,
    session: Session,
    instrument_picked: bool,
    place: Option<Place>,
    /// Whether the bars have changed since the session was built from
    /// them. Older versions of the app don't say.
    #[serde(default)]
    stale: Option<bool>,
    /// How a person had the pages put straight.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    adjusted: Vec<Option<Adjust>>,
    /// Where it starts in a file of several parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_page: Option<usize>,
}

#[derive(Serialize)]
struct OnePart {
    version: u32,
    making: Making,
    #[serde(flatten)]
    part: Part,
}

#[derive(Serialize, Deserialize)]
struct Parts {
    version: u32,
    /// The part being worked on.
    current: usize,
    /// How the score is made into files. Older versions of the app don't
    /// say.
    #[serde(default)]
    making: Making,
    parts: Vec<Part>,
}

/// Read before the rest, which another version may have changed.
#[derive(Deserialize)]
struct Version {
    version: u32,
    #[serde(default)]
    making: Making,
}

/// Whether `path` is saved work rather than a sheet, by its name or, if
/// it was given another, by being a zip file.
pub fn is_work(path: &Path) -> bool {
    let mut magic = [0; 4];
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
        || File::open(path).is_ok_and(|mut f| f.read_exact(&mut magic).is_ok())
            && magic == *b"PK\x03\x04"
}

/// Saves `project` to `path`. An earlier save there stays whole until the
/// new one is.
pub fn save(project: &Project, path: &Path) -> Result<(), String> {
    let error = |e: String| format!("couldn't save {}: {e}", path.display());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    let written = File::create(&part)
        .map_err(|e| e.to_string())
        .and_then(|file| write(project, file))
        .and_then(|file| file.sync_all().map_err(|e| e.to_string()))
        .and_then(|()| std::fs::rename(&part, path).map_err(|e| e.to_string()));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(error)
}

fn write<W: Write + Seek>(project: &Project, to: W) -> Result<W, String> {
    let mut parts: Vec<Part> = project.docs().iter().map(|d| Part::of(d)).collect();
    let several = parts.len() > 1;
    let left_out = if parts.iter().any(Part::leaves_out_staves) {
        LEFT_OUT
    } else {
        0
    };
    let regrouped = if parts.iter().any(Part::is_regrouped) {
        REGROUPED
    } else {
        0
    };
    let json = if several {
        serde_json::to_vec(&Parts {
            version: PARTS + left_out + regrouped,
            current: project.current_index(),
            making: project.making,
            parts,
        })
    } else {
        let part = parts.pop().ok_or("there is nothing to save")?;
        serde_json::to_vec(&OnePart {
            version: ONE_PART + left_out + regrouped,
            making: project.making,
            part,
        })
    }
    .map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(to);
    let options = SimpleFileOptions::default();
    let deflated = options.compression_method(CompressionMethod::Deflated);
    zip.start_file("work.json", deflated)
        .map_err(|e| e.to_string())?;
    zip.write_all(&json).map_err(|e| e.to_string())?;
    // A PNG is compressed already.
    let stored = options.compression_method(CompressionMethod::Stored);
    for (p, doc) in project.docs().iter().enumerate() {
        for (i, png) in doc.pages.iter().enumerate() {
            zip.start_file(page_name(several.then_some(p), i), stored)
                .map_err(|e| e.to_string())?;
            zip.write_all(png).map_err(|e| e.to_string())?;
        }
        for (i, original) in doc.originals.iter().enumerate() {
            let Some(png) = original else { continue };
            zip.start_file(original_name(several.then_some(p), i), stored)
                .map_err(|e| e.to_string())?;
            zip.write_all(png).map_err(|e| e.to_string())?;
        }
    }
    zip.finish().map_err(|e| e.to_string())
}

/// Opens work saved at `path`.
pub fn load(path: &Path) -> Result<Project, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut project = read(file)?;
    project.file = Some(path.to_path_buf());
    Ok(project)
}

fn read<R: Read + Seek>(from: R) -> Result<Project, String> {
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
    let Version { version, making } =
        serde_json::from_slice(&json).map_err(|e| damaged(e.to_string()))?;
    if version > PARTS + LEFT_OUT + REGROUPED {
        return Err("it was saved by a newer version of transcribr".into());
    }
    // Odd: what is added is even.
    if version % 2 == ONE_PART {
        let part: Part = serde_json::from_slice(&json).map_err(|e| damaged(e.to_string()))?;
        let doc = part.into_doc(None, entry)?;
        let mut project = Project::new(vec![doc], 0);
        project.making = making;
        return Ok(project);
    }
    let work: Parts = serde_json::from_slice(&json).map_err(|e| damaged(e.to_string()))?;
    if work.parts.is_empty() {
        return Err(damaged("it has no parts".into()));
    }
    let docs = work
        .parts
        .into_iter()
        .enumerate()
        .map(|(p, part)| part.into_doc(Some(p), &mut entry))
        .collect::<Result<_, _>>()?;
    let mut project = Project::new(docs, work.current);
    project.making = work.making;
    Ok(project)
}

fn damaged(e: String) -> String {
    format!("it isn't work saved by transcribr, or is damaged ({e})")
}

impl Part {
    fn leaves_out_staves(&self) -> bool {
        let raw = self.raw.iter().flat_map(|p| &p.systems);
        raw.map(|s| &s.parts)
            .chain(self.structure.systems.iter().map(|s| &s.parts))
            .any(|parts| !parts.iter().copied().eq(0..parts.len()))
    }

    fn is_regrouped(&self) -> bool {
        let mut lines = self.structure.systems.iter();
        let edited =
            |l: &SystemBars| !l.sources.is_empty() || l.bars.iter().any(|b| !b.columns.is_empty());
        !self.structure.removed.is_empty() || lines.any(edited)
    }

    fn of(doc: &Doc) -> Part {
        Part {
            inputs: doc.inputs.clone(),
            pages: doc.sizes.clone(),
            raw: doc.raw.clone(),
            exact: doc.exact.clone(),
            reread: doc.reread.clone(),
            structure: doc.structure.clone(),
            bars_checked: doc.bars_checked,
            session: doc.session.clone(),
            instrument_picked: doc.instrument_picked,
            place: doc.place,
            stale: Some(doc.stale),
            adjusted: doc.adjusted.clone(),
            first_page: doc.first_page,
        }
    }

    /// The part again, number `index` if there are several, with its pages
    /// from the file's entries.
    fn into_doc(
        self,
        index: Option<usize>,
        mut entry: impl FnMut(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Doc, String> {
        let count = self.pages.len();
        let measures = self.session.parts.iter().flat_map(|p| &p.measures);
        if count == 0
            || self.raw.len() != count
            || self.structure.systems.iter().any(|s| s.page >= count)
            || measures.flat_map(|m| m.location).any(|l| l.page >= count)
        {
            return Err(damaged("its pages don't match its music".into()));
        }
        // Saved in the bars step, they may have been half checked.
        let in_bars = self.place.is_some_and(|p| p.step == Step::Bars);
        let mut structure = self.structure;
        structure.read_clefs(&self.raw);
        if structure.players.is_empty() {
            structure.players = self.session.players();
        }
        let mut exact = self.exact;
        exact.resize(count, true);
        let mut adjusted = self.adjusted;
        adjusted.resize(count, None);
        // Only there for pages that were put straight, and in files from
        // versions of the app that keep them: they can be done without.
        let originals = (0..count)
            .map(|i| entry(&original_name(index, i)).ok().map(Into::into))
            .collect();
        Ok(Doc {
            id: next_id(),
            inputs: self.inputs,
            raw: self.raw,
            exact,
            reread: self.reread,
            structure,
            bars_checked: self.bars_checked,
            session: self.session,
            pages: (0..count)
                .map(|i| entry(&page_name(index, i)).map(Into::into))
                .collect::<Result<_, _>>()?,
            sizes: self.pages,
            originals,
            adjusted,
            instrument_picked: self.instrument_picked,
            place: self.place,
            stale: self.stale.unwrap_or(in_bars),
            first_page: self.first_page,
        })
    }
}

/// Where page `index` is as it was scanned.
fn original_name(part: Option<usize>, index: usize) -> String {
    page_name(part, index).replace(".png", ".original.png")
}

/// Where page `index` is, of part `part` if there are several.
fn page_name(part: Option<usize>, index: usize) -> String {
    let page = format!("pages/{}.png", index + 1);
    match part {
        Some(part) => format!("parts/{}/{page}", part + 1),
        None => page,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::on;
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
                    marks: Vec::new(),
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
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![bar(0), bar(1)],
                }],
                parts: Vec::new(),
            }],
        }];
        let session = Session::from_pages(&raw);
        let mut structure = Structure::of(&raw);
        structure.players = session.players();
        Doc {
            id: next_id(),
            inputs: vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            exact: vec![false],
            reread: Vec::new(),
            structure,
            bars_checked: false,
            session,
            raw,
            pages: vec![b"\x89PNG page"[..].into()],
            originals: vec![Some(b"\x89PNG as scanned"[..].into())],
            adjusted: vec![None],
            sizes: vec![PageSize {
                width: 200,
                height: 100,
            }],
            instrument_picked: false,
            place: None,
            stale: false,
            first_page: None,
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

    fn one(doc: Doc) -> Project {
        Project::new(vec![doc], 0)
    }

    fn saved(project: &Project) -> Vec<u8> {
        write(project, Cursor::new(Vec::new()))
            .unwrap()
            .into_inner()
    }

    fn json(file: &[u8]) -> serde_json::Value {
        let mut zip = ZipArchive::new(Cursor::new(file)).unwrap();
        let entry = zip.by_name("work.json").unwrap();
        serde_json::from_reader(entry).unwrap()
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

    /// What the window is told of a document, but for which one it is.
    fn opened(doc: &mut Doc) -> String {
        let mut opened = doc.opened();
        opened.id = 0;
        serde_json::to_string(&opened).unwrap()
    }

    #[test]
    fn saved_work_opens_as_it_was() {
        let mut before = doc();
        before.set_player(0, &on(Some("alto sax"))).unwrap();
        before.choose(0, 1, 1).unwrap();
        before.set_markings(0, 1, &[forte()]).unwrap();
        before.place = Some(Place {
            step: Step::Notes,
            selected: Some((0, 1)),
        });
        let mut before = one(before);
        let mut after = read(Cursor::new(saved(&before))).unwrap();
        assert_eq!(opened(after.current()), opened(before.current()));
        assert_eq!(after.current().pages, before.current().pages);
        assert_eq!(after.current().originals, before.current().originals);
        assert_eq!(
            after.write().unwrap().files[0].musicxml,
            before.write().unwrap().files[0].musicxml
        );
    }

    #[test]
    fn several_parts_open_as_they_were() {
        let mut bass = doc();
        bass.inputs = vec![PathBuf::from("/x/All of Me - Bass.pdf")];
        bass.pages = vec![b"\x89PNG bass"[..].into()];
        bass.choose(0, 0, 1).unwrap();
        bass.set_markings(0, 1, &[forte()]).unwrap();
        bass.place = Some(Place {
            step: Step::Bars,
            selected: Some((0, 1)),
        });
        let mut structure = bass.structure.clone();
        structure.systems[0].bars.pop();
        assert!(bass.keep_bars(structure));
        let mut before = Project::new(vec![doc(), bass], 1);
        let file = saved(&before);
        // An older app says it's too new, rather than damaged.
        assert_eq!(json(&file)["version"], 2);
        let mut after = read(Cursor::new(file)).unwrap();
        assert_eq!(
            serde_json::to_string(&after.view()).unwrap(),
            serde_json::to_string(&before.view()).unwrap()
        );
        for part in 0..2 {
            let (a, b) = (after.part(part).unwrap(), before.part(part).unwrap());
            assert_eq!(a.pages, b.pages);
            assert_eq!(opened(a), opened(b));
        }
        assert_eq!(
            after.write().unwrap().files[0].musicxml,
            before.write().unwrap().files[0].musicxml
        );
    }

    #[test]
    fn work_saved_before_there_were_parts_opens() {
        // Half checked bars, which such a file doesn't point out.
        let mut before = doc();
        before.structure.systems[0].bars.pop();
        before.place = Some(Place {
            step: Step::Bars,
            selected: None,
        });
        let mut work = json(&saved(&one(before)));
        assert_eq!(work["version"], 1);
        work.as_object_mut().unwrap().remove("stale").unwrap();
        let mut after = read(with_json(&work.to_string())).unwrap();
        assert_eq!(after.docs().len(), 1);
        // The score has the bars as they were left.
        let score = after.write().unwrap().files[0].musicxml.clone();
        assert_eq!(score.matches("<measure ").count(), 1);
    }

    #[test]
    fn bars_read_again_are_saved_and_older_files_open_without_them() {
        let mut before = doc();
        let mut structure = before.structure.clone();
        structure.systems[0].bars[1].x1 -= 5;
        let bar = &structure.systems[0].bars[1];
        let mut measure = before.raw[0].systems[0].staves[0].measures[1].clone();
        measure.events.pop();
        before.reread.push(Reread {
            page: 0,
            staff: (20, 60),
            x0: bar.x0,
            x1: bar.x1,
            measure,
        });
        before.set_structure(structure.clone());
        let file = saved(&one(before));
        let mut work = json(&file);
        let mut after = read(Cursor::new(file)).unwrap();
        let after = after.current();
        assert_eq!((after.reread.len(), &after.exact[..]), (1, &[false][..]));
        assert!(after.to_reread(&structure).is_empty());
        let session = after.session.clone();
        after.set_structure(structure.clone());
        assert_eq!(after.session, session);

        // As saved before bars were read again: it isn't known how its
        // pages were read, so only a line drawn in is.
        for key in ["exact", "reread"] {
            work.as_object_mut().unwrap().remove(key).unwrap();
        }
        let mut old = read(with_json(&work.to_string())).unwrap();
        let old = old.current();
        assert_eq!(old.session, session);
        assert_eq!(old.exact, [true]);
        assert!(old.to_reread(&structure).is_empty());
        structure.systems[0].added = true;
        assert_eq!(old.to_reread(&structure).len(), 1);
    }

    #[test]
    fn the_bars_can_still_be_corrected_without_losing_choices() {
        let mut before = doc();
        before.set_structure(before.structure.clone());
        before.choose(0, 1, 1).unwrap();
        before.set_markings(0, 1, &[forte()]).unwrap();
        let mut after = read(Cursor::new(saved(&one(before)))).unwrap();
        let after = after.current();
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
        let mut work = one(doc());
        save(&work, &path).unwrap();
        work.current().choose(0, 0, 1).unwrap();
        save(&work, &path).unwrap();
        let mut loaded = load(&path).unwrap();
        assert_eq!(loaded.current().session, work.current().session);
        assert_eq!(loaded.file.as_deref(), Some(path.as_path()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // Recognized for what it is under another name; a PDF isn't it.
        let renamed = dir.join("work.zip");
        std::fs::rename(&path, &renamed).unwrap();
        assert!(is_work(&renamed));
        let pdf = dir.join("sheet.pdf");
        std::fs::write(&pdf, b"%PDF-1.7").unwrap();
        assert!(!is_work(&pdf));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_that_cannot_be_used_are_refused() {
        let error = |file| read(file).err().unwrap();
        assert!(error(Cursor::new(b"nonsense".to_vec())).contains("damaged"));
        assert!(error(with_json("{}")).contains("damaged"));
        assert!(error(with_json(r#"{"version": 9}"#)).contains("newer version"));
        let none = r#"{"version": 2, "current": 0, "parts": []}"#;
        assert!(error(with_json(none)).contains("damaged"));

        let mut misplaced = doc();
        misplaced.structure.systems[0].page = 7;
        assert!(error(Cursor::new(saved(&one(misplaced)))).contains("damaged"));
        let mut cut = saved(&one(doc()));
        cut.truncate(cut.len() / 2);
        assert!(error(Cursor::new(cut)).contains("damaged"));
    }

    #[test]
    fn work_with_lines_taken_out_is_saved_as_a_newer_version() {
        let mut doc = doc();
        let second = doc.raw[0].systems[0].clone();
        doc.raw[0].systems.push(second);
        doc.structure.removed.push((0, 1));
        doc.set_structure(doc.structure.clone());
        let file = saved(&one(doc));
        assert_eq!(json(&file)["version"], 5);
        let mut project = read(Cursor::new(file)).unwrap();
        let again = project.part(0).unwrap();
        assert_eq!(again.structure.removed, [(0, 1)]);
        assert_eq!(again.session.parts[0].measures.len(), 2);
    }

    #[test]
    fn lines_that_leave_out_parts_are_saved_as_a_newer_version() {
        let mut doc = doc();
        let mut second = doc.raw[0].systems[0].clone();
        second.staves.push(second.staves[0].clone());
        second.parts = vec![1, 2];
        doc.raw[0].systems.push(second);
        doc.structure = Structure::of(&doc.raw);
        doc.session = Session::from_pages(&doc.raw);
        assert_eq!(doc.session.parts.len(), 3);
        let file = write(&Project::new(vec![doc], 0), Cursor::new(Vec::new())).unwrap();
        assert_eq!(json(file.get_ref())["version"], 3);
        let mut project = read(file).unwrap();
        let again = project.part(0).unwrap();
        assert_eq!(again.structure.systems[1].parts, [1, 2]);
    }
}
