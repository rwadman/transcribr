//! The transcribr desktop app. The window (in `ui/`) shows the pages and
//! the uncertain measures; these commands do the work, calling the
//! library directly: recognize, choose readings, write verified output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod doc;
mod musescore;

use std::path::PathBuf;
use std::sync::Mutex;

use doc::{Doc, Opened};
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use transcribr_sanitize::{ChoiceError, Reading, ReadingError, Structure};

/// File types the app opens.
const INPUT_TYPES: &[&str] = &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp"];

#[derive(Default)]
struct AppState {
    /// Files given on the command line (`transcribr --review`).
    initial: Vec<PathBuf>,
    doc: Mutex<Option<Doc>>,
}

impl AppState {
    fn with_doc<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Doc) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut doc = self
            .doc
            .lock()
            .map_err(|_| "the app's state is broken".to_string())?;
        f(doc.as_mut().ok_or("no sheet is open".to_string())?)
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

#[tauri::command]
async fn open_files(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<PathBuf>,
) -> Result<Opened, String> {
    if paths.is_empty() {
        return Err("no file given".into());
    }
    let inputs = paths.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        let recognized = transcribr_pipeline::recognize(&inputs, |index, _| {
            let _ = app.emit(
                "progress",
                Progress {
                    message: format!("Read page {}", index + 1),
                },
            );
        })
        .map_err(|e| e.to_string())?;
        if recognized.is_empty() {
            return Err("the file has no pages".to_string());
        }
        Ok(Doc::new(inputs, &recognized))
    })
    .await
    .map_err(|e| e.to_string())??;
    let opened = doc.opened();
    *state.doc.lock().map_err(|_| "the app's state is broken")? = Some(doc);
    Ok(opened)
}

/// A page as PNG, sent as raw bytes rather than JSON.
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
    state.with_doc(|doc| {
        doc.saved_is_current = false;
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
    state.with_doc(|doc| {
        let (reading, flagged) = doc.edit(part, measure, reading)?;
        doc.saved_is_current = false;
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
    state.with_doc(|doc| {
        doc.session
            .link(part, measure, to)
            .map_err(|e| e.to_string())?;
        doc.saved_is_current = false;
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
    state.with_doc(|doc| {
        doc.session
            .unlink(part, measure)
            .map_err(|e| e.to_string())?;
        doc.saved_is_current = false;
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
    state.with_doc(|doc| {
        doc.saved_is_current = false;
        doc.set_structure(structure);
        Ok(doc.opened())
    })
}

/// Sets what a single-part sheet is played on; `None` leaves it unnamed
/// at concert pitch. Returns the name as stored.
#[tauri::command]
fn set_instrument(
    state: State<'_, AppState>,
    name: Option<String>,
) -> Result<Option<&'static str>, String> {
    state.with_doc(|doc| {
        doc.saved_is_current = false;
        doc.set_instrument(name.as_deref())
    })
}

#[derive(Serialize)]
struct Exported {
    path: PathBuf,
    /// Verification failed and a blank skeleton was written instead.
    fell_back_to_skeleton: bool,
}

/// Asks where to save, then writes the score there (MusicXML, or `.mxl`
/// by the file name).
#[tauri::command]
async fn export(app: AppHandle, state: State<'_, AppState>) -> Result<Option<Exported>, String> {
    let (title, folder) = state.with_doc::<_, String>(|doc| {
        let folder = doc
            .inputs
            .first()
            .and_then(|p| p.parent())
            .map(PathBuf::from);
        Ok((doc.title(), folder))
    })?;
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Save the score")
        .set_file_name(format!("{title}.musicxml"))
        .add_filter("MusicXML", &["musicxml"])
        .add_filter("Compressed MusicXML", &["mxl"]);
    if let Some(folder) = folder {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    state.with_doc(|doc| {
        let written = doc.write(&path);
        std::fs::write(&path, &written.bytes)
            .map_err(|e| format!("couldn't save {}: {e}", path.display()))?;
        doc.saved = Some(path.clone());
        doc.saved_is_current = true;
        Ok(Some(Exported {
            path,
            fell_back_to_skeleton: written.fell_back_to_skeleton,
        }))
    })
}

/// Opens the score in MuseScore: the saved file if nothing has changed
/// since it was saved, else a fresh copy in the temporary folder.
#[tauri::command]
fn open_in_musescore(state: State<'_, AppState>) -> Result<PathBuf, String> {
    let path = state.with_doc::<_, String>(|doc| match (&doc.saved, doc.saved_is_current) {
        (Some(saved), true) => Ok(saved.clone()),
        _ => {
            let dir = std::env::temp_dir().join("transcribr");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let path = dir.join(format!("{}.musicxml", doc.title()));
            std::fs::write(&path, doc.write(&path).bytes)
                .map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
            Ok(path)
        }
    })?;
    musescore::open(&path)?;
    Ok(path)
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
