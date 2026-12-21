//! The transcribr desktop app. The window (in `ui/`) shows the pages and
//! the uncertain measures; these commands do the work, calling the
//! library directly: recognize, choose readings, write verified output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod doc;
mod project;

use std::path::PathBuf;
use std::sync::Mutex;

use doc::{Doc, Opened};
use project::{Project, ProjectView};
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use transcribr_pipeline::compare::Disagreement;
use transcribr_pipeline::musescore;
use transcribr_sanitize::{ChoiceError, Reading, ReadingError, Structure};

/// File types the app opens.
const INPUT_TYPES: &[&str] = &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp"];

#[derive(Default)]
struct AppState {
    /// Files given on the command line (`transcribr --review`).
    initial: Vec<PathBuf>,
    project: Mutex<Option<Project>>,
}

impl AppState {
    fn with_project<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Project) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut project = self
            .project
            .lock()
            .map_err(|_| "the app's state is broken".to_string())?;
        f(project.as_mut().ok_or("no sheet is open".to_string())?)
    }

    /// The part being worked on.
    fn with_doc<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Doc) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_project(|project| f(project.current()))
    }

    /// [`AppState::with_doc`], for what changes the score.
    fn change_doc<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Doc) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_project(|project| {
            let done = f(project.current())?;
            project.changed();
            Ok(done)
        })
    }
}

/// Progress while a sheet is read.
#[derive(Clone, Serialize)]
struct Progress {
    message: String,
}

#[tauri::command]
fn initial_files(state: State<'_, AppState>) -> Vec<PathBuf> {
    state.initial.clone()
}

#[tauri::command]
async fn pick_files(app: AppHandle) -> Option<Vec<PathBuf>> {
    let picked = app
        .dialog()
        .file()
        .set_title("Open sheet music")
        .add_filter("Sheet music (PDF or image)", INPUT_TYPES)
        .blocking_pick_files()?;
    picked.into_iter().map(|p| p.into_path().ok()).collect()
}

/// What was opened, and the files that couldn't be, with why.
#[derive(Serialize)]
struct OpenedFiles {
    #[serde(flatten)]
    opened: Opened,
    failed: Vec<String>,
}

/// Reads `paths` (see [`project::group`] for how files make parts) into a
/// new project, or as more parts of the one open if `add` is set, and
/// selects the first part read.
#[tauri::command]
async fn open_files(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<PathBuf>,
    add: bool,
) -> Result<OpenedFiles, String> {
    let groups = project::group(paths);
    if groups.is_empty() {
        return Err("no file given".into());
    }
    let (docs, failed) = tauri::async_runtime::spawn_blocking(move || {
        let mut docs = Vec::new();
        let mut failed = Vec::new();
        let count = groups.len();
        for (index, inputs) in groups.into_iter().enumerate() {
            let name = inputs[0]
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let progress = |what: String| {
                let message = if count > 1 {
                    format!("Part {} of {count}, {name}: {what}", index + 1)
                } else {
                    what
                };
                let _ = app.emit("progress", Progress { message });
            };
            progress("finding staves, bars and notes".to_string());
            let recognized = transcribr_pipeline::recognize(&inputs, |page, _| {
                progress(format!("read page {}", page + 1));
            });
            match recognized {
                Ok(pages) if !pages.is_empty() => docs.push(Doc::new(inputs, &pages)),
                Ok(_) => failed.push(format!("{name}: the file has no pages")),
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        (docs, failed)
    })
    .await
    .map_err(|e| e.to_string())?;
    if docs.is_empty() {
        return Err(failed.join("; "));
    }
    let mut project = state
        .project
        .lock()
        .map_err(|_| "the app's state is broken")?;
    let project = match project.as_mut() {
        Some(open) if add => open,
        _ => project.insert(Project::default()),
    };
    project.add(docs);
    Ok(OpenedFiles {
        opened: project.current().opened(),
        failed,
    })
}

/// The parts of the score, from the top.
#[tauri::command]
fn parts(state: State<'_, AppState>) -> Result<ProjectView, String> {
    state.with_project(|project| Ok(project.view()))
}

/// Goes to another part.
#[tauri::command]
fn select_part(state: State<'_, AppState>, index: usize) -> Result<Opened, String> {
    state.with_project(|project| {
        project.select(index)?;
        Ok(project.current().opened())
    })
}

/// Keeps the selected part's bars as they are, not finished with, before
/// going elsewhere.
#[tauri::command]
fn keep_bars(state: State<'_, AppState>, structure: Structure) -> Result<(), String> {
    state.change_doc(|doc| {
        doc.keep_bars(structure);
        Ok(())
    })
}

#[tauri::command]
fn move_part(state: State<'_, AppState>, from: usize, to: usize) -> Result<ProjectView, String> {
    state.with_project(|project| {
        project.move_part(from, to)?;
        Ok(project.view())
    })
}

/// Takes a part out of the score (not the last one).
#[tauri::command]
fn remove_part(state: State<'_, AppState>, index: usize) -> Result<ProjectView, String> {
    state.with_project(|project| {
        project.remove(index)?;
        Ok(project.view())
    })
}

/// Makes a part more pages of the part above it, which is then selected.
#[tauri::command]
fn join_part(state: State<'_, AppState>, index: usize) -> Result<Opened, String> {
    state.with_project(|project| {
        project.join(index)?;
        Ok(project.current().opened())
    })
}

/// Where the selected part differs from what the other parts say.
#[tauri::command]
fn disagreements(state: State<'_, AppState>) -> Result<Vec<Disagreement>, String> {
    state.with_project(|project| Ok(project.disagreements()))
}

/// A page of a part as PNG, sent as raw bytes rather than JSON.
#[tauri::command]
fn page_image(state: State<'_, AppState>, index: usize) -> Result<Response, String> {
    state.with_doc(|doc| {
        let png = doc.pages.get(index).ok_or("no such page")?;
        Ok(Response::new(png.clone()))
    })
}

/// Takes a reading; returns the measures still flagged.
#[tauri::command]
fn choose(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    reading: usize,
) -> Result<Vec<(usize, usize)>, String> {
    state.change_doc(|doc| {
        doc.choose(part, measure, reading)
            .map_err(|e| e.to_string())
    })
}

/// One measure as a reading would write it, as MusicXML, for showing it
/// as notation.
#[tauri::command]
fn reading_musicxml(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    reading: usize,
) -> Result<String, String> {
    state.with_doc(|doc| {
        transcribr_pipeline::reading_musicxml(&doc.session, part, measure, reading)
            .ok_or_else(|| "no such reading".to_string())
    })
}

/// Why a reading written by hand can't be taken: what doesn't fit, for
/// the window to explain, or another error as text.
#[derive(Serialize)]
#[serde(untagged)]
enum EditError {
    Reading(ReadingError),
    Other(String),
}

impl From<ChoiceError> for EditError {
    fn from(e: ChoiceError) -> EditError {
        match e {
            ChoiceError::Invalid { error, .. } => EditError::Reading(error),
            e => EditError::Other(e.to_string()),
        }
    }
}

impl From<String> for EditError {
    fn from(e: String) -> EditError {
        EditError::Other(e)
    }
}

/// A reading being written by hand, as notation, if it fits the measure.
#[tauri::command]
fn draft_musicxml(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    reading: Reading,
) -> Result<String, EditError> {
    state.with_doc(|doc| {
        Ok(transcribr_pipeline::draft_musicxml(
            &doc.session,
            part,
            measure,
            &reading,
        )?)
    })
}

#[derive(Serialize)]
struct Edited {
    /// The reading's index in its measure.
    reading: usize,
    flagged: Vec<(usize, usize)>,
}

/// Takes a reading written by hand.
#[tauri::command]
fn edit(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    reading: Reading,
) -> Result<Edited, EditError> {
    state.change_doc(|doc| {
        let (reading, flagged) = doc.edit(part, measure, reading)?;
        Ok(Edited { reading, flagged })
    })
}

/// Makes a measure play the same as another; returns the measures still
/// flagged.
#[tauri::command]
fn link(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    to: usize,
) -> Result<Vec<(usize, usize)>, String> {
    state.change_doc(|doc| {
        doc.session
            .link(part, measure, to)
            .map_err(|e| e.to_string())?;
        Ok(doc.session.flagged())
    })
}

/// Makes a measure play its own reading again; returns the measures
/// still flagged.
#[tauri::command]
fn unlink(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
) -> Result<Vec<(usize, usize)>, String> {
    state.change_doc(|doc| {
        doc.session
            .unlink(part, measure)
            .map_err(|e| e.to_string())?;
        Ok(doc.session.flagged())
    })
}

/// The other measures of a part that look like this one.
#[tauri::command]
fn lookalikes(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
) -> Result<Vec<usize>, String> {
    state.with_doc(|doc| Ok(doc.session.lookalikes(part, measure)))
}

/// Takes the bars as checked: the session is rebuilt from them. Returns
/// the document as newly opened.
#[tauri::command]
fn set_structure(state: State<'_, AppState>, structure: Structure) -> Result<Opened, String> {
    state.change_doc(|doc| {
        doc.set_structure(structure);
        Ok(doc.opened())
    })
}

/// Sets what a part (of a single-part sheet) is played on; `None` leaves
/// it unnamed at concert pitch. Returns the name as stored.
#[tauri::command]
fn set_instrument(
    state: State<'_, AppState>,
    part: usize,
    name: Option<String>,
) -> Result<Option<&'static str>, String> {
    state.with_project(|project| {
        let name = project.part(part)?.set_instrument(name.as_deref())?;
        project.changed();
        Ok(name)
    })
}

#[derive(Serialize)]
struct Exported {
    path: PathBuf,
    /// The parts whose music failed verification, and that are blank for
    /// that reason.
    blank: Vec<String>,
    /// Where the parts don't agree.
    warnings: Vec<String>,
}

/// Asks where to save, then writes the score there (MusicXML, `.mxl`, or
/// `.mscz` with MuseScore installed, by the file name).
#[tauri::command]
async fn export(app: AppHandle, state: State<'_, AppState>) -> Result<Option<Exported>, String> {
    let (title, folder) =
        state.with_project::<_, String>(|project| Ok((project.title(), project.folder())))?;
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Save the score")
        .set_file_name(format!("{title}.musicxml"))
        .add_filter("MusicXML", &["musicxml"])
        .add_filter("Compressed MusicXML", &["mxl"]);
    if musescore::find().is_some() {
        dialog = dialog.add_filter("MuseScore", &["mscz"]);
    }
    if let Some(folder) = folder {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    let output = state.with_project(Project::write)?;
    // Not while holding the project: MuseScore may have to convert it.
    transcribr_pipeline::merge::save(&output.musicxml, &path, false)
        .map_err(|e| format!("couldn't save {e}"))?;
    state.with_project(|project| {
        project.saved_as(path.clone());
        Ok(Some(Exported {
            path,
            blank: output.blank,
            warnings: output.warnings,
        }))
    })
}

/// Opens the score in MuseScore: the saved file if nothing has changed
/// since it was saved, else a fresh copy in the temporary folder.
#[tauri::command]
fn open_in_musescore(state: State<'_, AppState>) -> Result<Exported, String> {
    let exported = state.with_project::<_, String>(|project| {
        if let Some(path) = project.saved() {
            return Ok(Exported {
                path,
                blank: Vec::new(),
                warnings: Vec::new(),
            });
        }
        let dir = std::env::temp_dir().join("transcribr");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}.musicxml", project.title()));
        let output = project.write()?;
        std::fs::write(&path, output.musicxml)
            .map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
        Ok(Exported {
            path,
            blank: output.blank,
            warnings: output.warnings,
        })
    })?;
    musescore::open(&exported.path)?;
    Ok(exported)
}

fn main() {
    // Anything that isn't an option is a file to open (macOS may add a
    // `-psn_…` process serial number to an app's arguments).
    let initial = std::env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        .collect();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            initial,
            ..AppState::default()
        })
        .invoke_handler(tauri::generate_handler![
            initial_files,
            pick_files,
            open_files,
            parts,
            select_part,
            keep_bars,
            move_part,
            remove_part,
            join_part,
            disagreements,
            page_image,
            choose,
            reading_musicxml,
            draft_musicxml,
            edit,
            set_structure,
            link,
            unlink,
            lookalikes,
            set_instrument,
            export,
            open_in_musescore,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the transcribr app");
}
