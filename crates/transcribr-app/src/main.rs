//! The transcribr desktop app. The window (in `ui/`) shows the pages and
//! the uncertain measures; these commands do the work, calling the
//! library directly: recognize, choose readings, write verified output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod doc;
mod musescore;
mod project;
#[cfg(target_os = "macos")]
mod quit;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use doc::{Doc, Opened};
use project::Place;
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, Window, WindowEvent};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use transcribr_sanitize::{BarMarkings, ChoiceError, Marking, Reading, ReadingError, Structure};

/// File types the app opens.
const INPUT_TYPES: &[&str] = &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp"];

#[derive(Default)]
struct AppState {
    /// Files given on the command line (`transcribr --review`).
    initial: Vec<PathBuf>,
    doc: Mutex<Option<Doc>>,
    /// The window has work that isn't saved: ask before closing it.
    unsaved: AtomicBool,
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
    let types = [INPUT_TYPES, &[project::EXTENSION]].concat();
    let picked = app
        .dialog()
        .file()
        .set_title("Open sheet music or saved work")
        .add_filter("Sheet music or saved work", &types)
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
        if inputs.iter().any(|p| project::is_project(p)) {
            return match &inputs[..] {
                [saved] => project::load(saved),
                _ => Err("saved work has to be opened on its own".to_string()),
            };
        }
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

/// A measure to draw as notation: see [`transcribr_pipeline::Snippet`].
#[derive(Serialize)]
struct Snippet {
    musicxml: String,
    measure: usize,
}

impl From<transcribr_pipeline::Snippet> for Snippet {
    fn from(s: transcribr_pipeline::Snippet) -> Snippet {
        Snippet {
            musicxml: s.musicxml,
            measure: s.measure,
        }
    }
}

/// One measure as a reading would write it, for showing it as notation.
#[tauri::command]
fn reading_musicxml(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    reading: usize,
) -> Result<Snippet, String> {
    state.with_doc(|doc| {
        transcribr_pipeline::reading_musicxml(&doc.session, part, measure, reading)
            .map(Snippet::from)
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
) -> Result<Snippet, EditError> {
    state.with_doc(|doc| {
        Ok(transcribr_pipeline::draft_musicxml(&doc.session, part, measure, &reading)?.into())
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

/// A measure's dynamics, hairpins, rehearsal and tempo marks and text.
#[tauri::command]
fn markings(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
) -> Result<BarMarkings, String> {
    state.with_doc(|doc| {
        doc.session
            .markings(part, measure)
            .map_err(|e| e.to_string())
    })
}

/// Replaces a measure's markings; returns them as they now are.
#[tauri::command]
fn set_markings(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
    markings: Vec<Marking>,
) -> Result<BarMarkings, String> {
    state.with_doc(|doc| {
        let now = doc
            .set_markings(part, measure, &markings)
            .map_err(|e| match e {
                ChoiceError::Unmarkable { reason, .. } => reason.to_string(),
                e => e.to_string(),
            })?;
        doc.saved_is_current = false;
        Ok(now)
    })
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
    let (title, folder) = state.with_doc::<_, String>(|doc| Ok((doc.title(), doc.folder())))?;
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

/// Saves the work so far, to go on with later: where it was saved
/// before, or where the person says if it hasn't been. `structure` is
/// the bars as the window has them, perhaps half checked. Returns the
/// file, or `None` if they changed their mind.
#[tauri::command]
async fn save_work(
    app: AppHandle,
    state: State<'_, AppState>,
    structure: Structure,
    place: Place,
) -> Result<Option<PathBuf>, String> {
    let (title, folder, project) =
        state.with_doc::<_, String>(|doc| Ok((doc.title(), doc.folder(), doc.project.clone())))?;
    let path = match project {
        Some(path) => path,
        None => {
            let mut dialog = app
                .dialog()
                .file()
                .set_title("Save your work so far")
                .set_file_name(format!("{title}.{}", project::EXTENSION))
                .add_filter("transcribr work", &[project::EXTENSION]);
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            let Some(path) = dialog.blocking_save_file() else {
                return Ok(None);
            };
            path.into_path().map_err(|e| e.to_string())?
        }
    };
    state.with_doc(|doc| {
        doc.structure = structure;
        doc.place = Some(place);
        let saved = project::save(doc, &path);
        // If it can't be saved there, the next try asks where.
        doc.project = saved.is_ok().then(|| path.clone());
        saved.map(|()| Some(path))
    })
}

/// The window says whether it has work that isn't saved. It knows of
/// changes that haven't come here yet: bars being checked, a bar being
/// written.
#[tauri::command]
fn set_unsaved(state: State<'_, AppState>, unsaved: bool) {
    state.unsaved.store(unsaved, Ordering::Relaxed);
}

/// What to do with unsaved work before leaving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Leave {
    Save,
    Discard,
    Cancel,
}

const SAVE: &str = "Save";
const DISCARD: &str = "Don't Save";

impl From<MessageDialogResult> for Leave {
    fn from(answer: MessageDialogResult) -> Leave {
        match answer {
            MessageDialogResult::Yes => Leave::Save,
            MessageDialogResult::No => Leave::Discard,
            MessageDialogResult::Custom(label) if label == SAVE => Leave::Save,
            MessageDialogResult::Custom(label) if label == DISCARD => Leave::Discard,
            _ => Leave::Cancel,
        }
    }
}

/// Asks what to do with the unsaved work. `writing`: a bar is being
/// written, which saving leaves out.
#[tauri::command]
async fn ask_unsaved(
    window: WebviewWindow,
    state: State<'_, AppState>,
    writing: bool,
) -> Result<Leave, String> {
    let title = state.with_doc::<_, String>(|doc| Ok(doc.title()))?;
    let mut message = "Your changes will be lost if you don't save them.".to_string();
    if writing {
        message +=
            " The bar you're writing isn't saved either way: to keep it, cancel and use it first.";
    }
    let answer = window
        .dialog()
        .message(message)
        .title(format!("Save your progress on “{title}”?"))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            SAVE.into(),
            DISCARD.into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .blocking_show_with_result();
    Ok(answer.into())
}

/// Closes the window without asking (again).
#[tauri::command]
fn close_window(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    state.unsaved.store(false, Ordering::Relaxed);
    window.close().map_err(|e| e.to_string())
}

/// With unsaved work, has the window ask about it (it then calls
/// [`close_window`]) and returns true: don't close or quit yet.
fn ask_first(app: &AppHandle) -> bool {
    if !app.state::<AppState>().unsaved.load(Ordering::Relaxed) {
        return false;
    }
    if let Some(window) = app.get_webview_window("main") {
        // The question is shown on the window, so it has to be seen.
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit("closing", ());
    }
    true
}

fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        if ask_first(window.app_handle()) {
            api.prevent_close();
        }
    }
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
        .setup(|_app| {
            #[cfg(target_os = "macos")]
            quit::install(_app.handle());
            Ok(())
        })
        .on_window_event(on_window_event)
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
            markings,
            set_markings,
            set_instrument,
            export,
            save_work,
            set_unsaved,
            ask_unsaved,
            close_window,
            open_in_musescore,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the transcribr app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_gives_up_unsaved_work() {
        use MessageDialogResult as R;
        assert_eq!(Leave::from(R::Custom(SAVE.into())), Leave::Save);
        assert_eq!(Leave::from(R::Custom(DISCARD.into())), Leave::Discard);
        assert_eq!(Leave::from(R::Custom("Cancel".into())), Leave::Cancel);
        assert_eq!(Leave::from(R::Cancel), Leave::Cancel);
        // As the window has it.
        assert_eq!(
            serde_json::to_string(&Leave::Discard).unwrap(),
            r#""discard""#
        );
    }
}
