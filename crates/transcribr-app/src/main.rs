//! The transcribr desktop app. The window (in `ui/`) shows the pages and
//! the uncertain measures; these commands do the work, calling the
//! library directly: recognize, choose readings, write verified output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod doc;
mod project;
#[cfg(target_os = "macos")]
mod quit;
mod work;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use doc::{Doc, Opened};
use project::{Project, ProjectView};
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, Window, WindowEvent};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use transcribr_pipeline::compare::Disagreement;
use transcribr_pipeline::musescore;
use transcribr_sanitize::{BarMarkings, ChoiceError, Marking, Reading, ReadingError, Structure};
use work::Place;

/// File types the app opens.
const INPUT_TYPES: &[&str] = &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp"];

#[derive(Default)]
struct AppState {
    /// Files given on the command line (`transcribr --review`).
    initial: Vec<PathBuf>,
    project: Mutex<Option<Project>>,
    /// Held while bars are read again, so that corrections are taken in
    /// the order they were made.
    correcting: tauri::async_runtime::Mutex<()>,
    /// The window has work that isn't saved: ask before closing it.
    unsaved: AtomicBool,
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
    let types = [INPUT_TYPES, &[work::EXTENSION]].concat();
    let picked = app
        .dialog()
        .file()
        .set_title("Open sheet music or saved work")
        .add_filter("Sheet music or saved work", &types)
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
/// selects the first part read. Saved work opens as it was left; among
/// other files, or to add, its parts are taken from it.
#[tauri::command]
async fn open_files(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<PathBuf>,
    add: bool,
) -> Result<OpenedFiles, String> {
    if let ([saved], false) = (&paths[..], add) {
        if work::is_work(saved) {
            let path = saved.clone();
            let mut opened = tauri::async_runtime::spawn_blocking(move || work::load(&path))
                .await
                .map_err(|e| e.to_string())??;
            let first = opened.current().opened();
            *state
                .project
                .lock()
                .map_err(|_| "the app's state is broken")? = Some(opened);
            return Ok(OpenedFiles {
                opened: first,
                failed: Vec::new(),
            });
        }
    }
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
            if work::is_work(&inputs[0]) {
                match work::load(&inputs[0]) {
                    Ok(saved) => docs.extend(saved.into_docs()),
                    Err(e) => failed.push(format!("{name}: {e}")),
                }
                continue;
            }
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

/// Keeps where someone is in the selected part and, while they check its
/// bars, those as they are, not finished with.
#[tauri::command]
fn keep_part(
    state: State<'_, AppState>,
    structure: Option<Structure>,
    place: Place,
) -> Result<(), String> {
    state.with_project(|project| {
        let doc = project.current();
        doc.place = Some(place);
        if structure.is_some_and(|s| doc.keep_bars(s)) {
            project.changed();
        }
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

/// Makes the pages of a part from `page` on a part of their own, which is
/// then selected.
#[tauri::command]
fn split_part(state: State<'_, AppState>, index: usize, page: usize) -> Result<Opened, String> {
    state.with_project(|project| {
        project.split(index, page)?;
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

/// One measure as a reading would write it, as MusicXML, for showing it
/// as notation.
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

/// A measure to draw over its place on the page, and which of its clef,
/// key and time are to be seen there.
#[derive(Serialize)]
struct PlacedSnippet {
    #[serde(flatten)]
    snippet: Snippet,
    bars: u32,
    clef: bool,
    key: bool,
    time: bool,
}

/// One measure as the score has it now, for drawing it over the scan.
#[tauri::command]
fn placed_musicxml(
    state: State<'_, AppState>,
    part: usize,
    measure: usize,
) -> Result<PlacedSnippet, String> {
    state.with_doc(|doc| {
        let placed = transcribr_pipeline::placed_musicxml(&doc.session, part, measure)
            .ok_or_else(|| "no such measure".to_string())?;
        Ok(PlacedSnippet {
            snippet: placed.snippet.into(),
            bars: placed.bars,
            clef: placed.clef,
            key: placed.key,
            time: placed.time,
        })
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
    state.change_doc(|doc| {
        doc.set_markings(part, measure, &markings)
            .map_err(|e| match e {
                ChoiceError::Unmarkable { reason, .. } => reason.to_string(),
                e => e.to_string(),
            })
    })
}

/// Takes the bars as checked: those that changed are read again on the
/// page, and the session is rebuilt from them all. Returns the document as
/// newly opened.
#[tauri::command]
async fn set_structure(
    app: AppHandle,
    state: State<'_, AppState>,
    structure: Structure,
) -> Result<Opened, String> {
    let _turn = state.correcting.lock().await;
    let (id, lines, pages) = state.with_doc::<_, String>(|doc| {
        let lines = doc.to_reread(&structure);
        let pages: BTreeMap<usize, Vec<u8>> = lines
            .iter()
            .map(|l| structure.systems[l.line].page)
            .filter_map(|page| Some((page, doc.pages.get(page)?.clone())))
            .collect();
        Ok((doc.id, lines, pages))
    })?;
    // Not while holding the project: this can take seconds.
    let (structure, found) = if lines.is_empty() {
        (structure, Vec::new())
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let count = lines.len();
            let found = doc::reread(&structure, &lines, &pages, |line| {
                let message = match count {
                    1 => "reading the changed bars".to_string(),
                    _ => format!("reading the changed bars, line {} of {count}", line + 1),
                };
                let _ = app.emit("progress", Progress { message });
            });
            (structure, found)
        })
        .await
        .map_err(|e| e.to_string())?
    };
    state.change_doc(|doc| {
        if doc.id != id {
            return Err(
                "the part changed while its bars were being read: check them again".to_string(),
            );
        }
        doc.reread.extend(found);
        doc.set_structure(structure);
        Ok(doc.opened())
    })
}

/// Finds the staves and bars of a line just drawn in, or `clicked` at that
/// row, with their clefs, keys and times. Returns the bars with them;
/// `None` if no staff was found. Nothing
/// is kept yet: the window has the bars while they are being checked.
#[tauri::command]
async fn find_bars(
    state: State<'_, AppState>,
    structure: Structure,
    line: usize,
    clicked: Option<u32>,
) -> Result<Option<Structure>, String> {
    let page = state.with_doc(|doc| {
        let page = structure.systems.get(line).ok_or("no such line")?.page;
        Ok::<_, String>(doc.pages.get(page).ok_or("no such page")?.clone())
    })?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut structure = structure;
        doc::find_bars(&mut structure, line, &page, clicked).then_some(structure)
    })
    .await
    .map_err(|e| e.to_string())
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
        project.saved_as(path.clone(), output.changes);
        Ok(Some(Exported {
            path,
            blank: output.blank,
            warnings: output.warnings,
        }))
    })
}

/// Saves the work so far, to go on with later: where it was saved
/// before, or where the person says if it hasn't been. Returns the file,
/// or `None` if they changed their mind.
#[tauri::command]
async fn save_work(app: AppHandle, state: State<'_, AppState>) -> Result<Option<PathBuf>, String> {
    let (title, folder, file) =
        state.with_project::<_, String>(|p| Ok((p.title(), p.folder(), p.file.clone())))?;
    let path = match file {
        Some(path) => path,
        None => {
            let mut dialog = app
                .dialog()
                .file()
                .set_title("Save your work so far")
                .set_file_name(format!("{title}.{}", work::EXTENSION))
                .add_filter("transcribr work", &[work::EXTENSION]);
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            let Some(path) = dialog.blocking_save_file() else {
                return Ok(None);
            };
            path.into_path().map_err(|e| e.to_string())?
        }
    };
    state.with_project(|project| {
        let saved = work::save(project, &path);
        // If it can't be saved there, the next try asks where.
        project.file = saved.is_ok().then(|| path.clone());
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
    let title = state.with_project::<_, String>(|project| Ok(project.title()))?;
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
        .setup(|app| {
            // Release builds bring the detector's and the text reader's
            // models along (see tauri.model.json); a model in the user's
            // data folder wins.
            if let Ok(resources) = app.path().resource_dir() {
                transcribr_pipeline::set_bundled_models(resources);
            }
            #[cfg(target_os = "macos")]
            quit::install(app.handle());
            Ok(())
        })
        .on_window_event(on_window_event)
        .invoke_handler(tauri::generate_handler![
            initial_files,
            pick_files,
            open_files,
            parts,
            select_part,
            keep_part,
            move_part,
            remove_part,
            join_part,
            split_part,
            disagreements,
            page_image,
            choose,
            reading_musicxml,
            placed_musicxml,
            draft_musicxml,
            edit,
            set_structure,
            find_bars,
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
