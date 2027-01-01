//! The transcribr desktop app. The window (in `ui/`) shows the pages and
//! the uncertain measures; these commands do the work, calling the
//! library directly: recognize, choose readings, write verified output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod doc;
mod missed;
mod project;
#[cfg(target_os = "macos")]
mod quit;
mod recovery;
mod settings;
mod windows;
mod work;

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use doc::{Doc, DraftBar, Drafted, EditedBar, Opened};
use project::{Making, Output, PlayerView, Project, ProjectView};
use recovery::{Found, Store};
use serde::Serialize;
use settings::{Appearance, SaveAs, Settings};
use tauri::ipc::{CommandArg, CommandItem, InvokeError, Response};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, Window, WindowEvent};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use transcribr_pipeline::compare::Disagreement;
use transcribr_pipeline::mscz::{self, Template};
use transcribr_pipeline::musescore;
use transcribr_pipeline::Adjust;
use transcribr_sanitize::{BarMarkings, ChoiceError, Marking, Player, ReadingError, Structure};
use work::Place;

/// File types the app opens.
const INPUT_TYPES: &[&str] = &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp"];

/// What the windows share.
#[derive(Default)]
struct AppState {
    /// The piece in each window, by the window's label.
    works: Mutex<HashMap<String, Arc<Work>>>,
    settings: Mutex<Settings>,
    /// Quitting: once a window has been dealt with, so are the others.
    quitting: AtomicBool,
    /// Where copies of unsaved work go; not there if it can't be made.
    copies: OnceLock<Store>,
}

impl AppState {
    fn works(&self) -> MutexGuard<'_, HashMap<String, Arc<Work>>> {
        self.works.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The piece in the window called `label`.
    fn work(&self, label: &str) -> Arc<Work> {
        self.works().entry(label.to_string()).or_default().clone()
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The window other than `label` that has the saved work at `path` open.
    fn has_open(&self, path: &Path, label: &str) -> Option<String> {
        let same = |file: &Path| {
            let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            real(file) == real(path)
        };
        let works = self.works();
        let mut others = works.iter().filter(|(l, _)| *l != label);
        others
            .find(|(_, work)| {
                let project = work.project.lock().ok();
                let file = project.and_then(|p| p.as_ref()?.file.clone());
                file.is_some_and(|f| same(&f))
            })
            .map(|(label, _)| label.clone())
    }
}

/// One window's piece.
#[derive(Default)]
struct Work {
    /// Files to open in it from the start.
    initial: Mutex<Vec<PathBuf>>,
    project: Mutex<Option<Project>>,
    /// Held while bars are read again, so that corrections are taken in
    /// the order they were made.
    correcting: tauri::async_runtime::Mutex<()>,
    /// The window has work that isn't saved: ask before closing it.
    unsaved: AtomicBool,
    /// Which reading of files is going on, or 0: one that is given up isn't
    /// any more.
    reading: AtomicU64,
    /// Held while the unsaved work is copied, or its copy removed.
    copied: Mutex<Copied>,
}

/// How far the copy of a window's unsaved work has come.
#[derive(Default)]
struct Copied {
    /// [`Project::changes`] of the copy there is.
    at: Option<u64>,
    /// The same when it was last looked at.
    seen: Option<u64>,
    /// How many looks ago it was copied.
    age: u32,
    /// It couldn't be copied, and the person knows.
    failed: bool,
}

/// The [`Work`] of the window a command came from.
struct Here(Arc<Work>);

impl Deref for Here {
    type Target = Work;
    fn deref(&self) -> &Work {
        &self.0
    }
}

impl<'de, R: Runtime> CommandArg<'de, R> for Here {
    fn from_command(command: CommandItem<'de, R>) -> Result<Here, InvokeError> {
        let window = command.message.webview_ref();
        Ok(Here(window.state::<AppState>().work(window.label())))
    }
}

impl Work {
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

    /// [`Work::with_doc`], for what changes the score.
    fn change_doc<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Doc) -> Result<T, E>,
    ) -> Result<T, E> {
        self.change(|project| {
            let done = f(project.current())?;
            project.changed();
            Ok(done)
        })
    }

    /// [`Work::with_project`], for what may change the score: if it did, it
    /// can be undone.
    fn change<T, E: From<String>>(
        &self,
        f: impl FnOnce(&mut Project) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_project(|project| {
            let (before, changes) = (project.state(), project.changes());
            let done = f(project)?;
            if project.changes() != changes {
                project.remember(before);
            }
            Ok(done)
        })
    }

    /// What was read as `ticket` can go in the window: from here on it's
    /// too late to give it up. False if it was.
    fn finish(&self, ticket: u64) -> bool {
        let reading = &self.reading;
        let order = Ordering::SeqCst;
        reading.compare_exchange(ticket, 0, order, order).is_ok()
    }

    fn copied(&self) -> MutexGuard<'_, Copied> {
        self.copied.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copies the work to `store`, if it isn't saved and has changed since it
    /// was copied. Looked at every [`LOOK`]: once nobody has changed anything
    /// since the last look, or after some with changes.
    fn copy_to(&self, store: &Store, label: &str) -> Result<(), String> {
        let mut copied = self.copied();
        if !self.unsaved.load(Ordering::Relaxed) {
            return Ok(());
        }
        let now = self.with_project::<_, String>(|p| Ok((p.state(), p.changes(), p.file.clone())));
        let Ok((state, changes, file)) = now else {
            return Ok(());
        };
        copied.age += 1;
        let settled = copied.seen.replace(changes) == Some(changes);
        if copied.at == Some(changes) || !(settled || copied.age > 4) {
            return Ok(());
        }
        // The project isn't held meanwhile: many pages take a moment.
        store.keep(label, &state.into_project(), file)?;
        (copied.at, copied.age) = (Some(changes), 0);
        Ok(())
    }
}

/// How often unsaved work is looked at, to be copied.
const LOOK: Duration = Duration::from_secs(4);

/// Copies the unsaved work of all windows while the app runs.
fn keep_copies(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(LOOK);
        let state = app.state::<AppState>();
        let Some(store) = state.copies.get() else {
            return;
        };
        let works: Vec<_> = state.works().clone().into_iter().collect();
        for (label, work) in works {
            let Err(e) = work.copy_to(store, &label) else {
                continue;
            };
            // Said once: the work itself is as it was.
            if !std::mem::replace(&mut work.copied().failed, true) {
                eprintln!("{e}");
                let _ = app.emit_to(&label, "not_copied", e);
            }
        }
    });
}

/// Where the copies of all runs are.
fn copies_folder(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(folder.join("recovery"))
}

/// The work in the window called `label` is saved, or isn't wanted: its copy
/// goes.
fn forget_copy(app: &AppHandle, label: &str, work: &Work) {
    let mut copied = work.copied();
    (copied.at, copied.seen) = (None, None);
    if let Some(store) = app.state::<AppState>().copies.get() {
        store.forget(label);
    }
}

/// Work left by a run of the app that ended before it was saved.
#[tauri::command]
fn recovered(app: AppHandle) -> Result<Vec<Found>, String> {
    Ok(recovery::found(&copies_folder(&app)?))
}

/// Deletes such work.
#[tauri::command]
fn discard_recovered(app: AppHandle, id: String) -> Result<Vec<Found>, String> {
    let folder = copies_folder(&app)?;
    recovery::discard(&folder, &id)?;
    Ok(recovery::found(&folder))
}

/// Opens such work in this window. It is saved where it was before.
#[tauri::command]
async fn open_recovered(
    window: WebviewWindow,
    state: Here,
    id: String,
) -> Result<OpenedFiles, String> {
    let app = window.app_handle();
    let folder = copies_folder(app)?;
    let all = recovery::found(&folder);
    let found = all.into_iter().find(|f| f.id == id);
    let found = found.ok_or("it isn't there any more")?;
    if let Some(file) = &found.file {
        only_here(&window, file)?;
    }
    // Read before it's taken over, should it be damaged.
    let copy = folder.join(&found.id);
    let mut project = tauri::async_runtime::spawn_blocking(move || work::load(&copy))
        .await
        .map_err(|e| e.to_string())??;
    project.file = found.file;
    let app_state = app.state::<AppState>();
    let store = app_state.copies.get().ok_or("there is no room for it")?;
    store.take(&folder, &id, window.label())?;
    state.unsaved.store(true, Ordering::Relaxed);
    let opened = project.current().opened();
    *state
        .project
        .lock()
        .map_err(|_| "the app's state is broken")? = Some(project);
    Ok(OpenedFiles {
        opened,
        failed: Vec::new(),
    })
}

/// What can be undone and redone.
#[derive(Serialize)]
struct History {
    undo: bool,
    redo: bool,
}

#[tauri::command]
fn history(state: Here) -> Result<History, String> {
    state.with_project(|project| {
        let (undo, redo) = project.history();
        Ok(History { undo, redo })
    })
}

/// Undoes the last change to the score, or with `again` makes it again.
/// Returns the part it was in, with the place to go to; `None` if there is
/// nothing to undo.
#[tauri::command]
fn undo(state: Here, again: bool) -> Result<Option<Opened>, String> {
    state.with_project(|project| {
        let stepped = project.step(again);
        Ok(stepped.then(|| project.current().opened()))
    })
}

/// Progress while a sheet is read.
#[derive(Clone, Serialize)]
struct Progress {
    message: String,
    /// From 0 to 1, if that can be said.
    done: Option<f64>,
}

/// Tells `window`, and no other, how far its work has come.
fn progress(window: &WebviewWindow, message: String, done: Option<f64>) {
    let _ = window.emit_to(window.label(), "progress", Progress { message, done });
}

#[tauri::command]
fn initial_files(state: Here) -> Vec<PathBuf> {
    // Only once: not again should the page be reloaded.
    let mut initial = state.initial.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut initial)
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
/// other files, or to add, its parts are taken from it. `None` if it was
/// given up ([`cancel_open`]) meanwhile: everything is as it was.
#[tauri::command]
async fn open_files(
    window: WebviewWindow,
    state: Here,
    paths: Vec<PathBuf>,
    add: bool,
) -> Result<Option<OpenedFiles>, String> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let ticket = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    state.reading.store(ticket, Ordering::SeqCst);
    let read = read_files(window, &state, paths, add, ticket).await;
    // What it came to doesn't matter either once it's given up.
    let given_up = !state.finish(ticket);
    match read {
        Err(_) if given_up => Ok(None),
        read => read,
    }
}

async fn read_files(
    window: WebviewWindow,
    state: &Here,
    paths: Vec<PathBuf>,
    add: bool,
    ticket: u64,
) -> Result<Option<OpenedFiles>, String> {
    let work = state.0.clone();
    let wanted = move || work.reading.load(Ordering::SeqCst) == ticket;
    if let ([saved], false) = (&paths[..], add) {
        if work::is_work(saved) {
            only_here(&window, saved)?;
            let path = saved.clone();
            let mut opened = tauri::async_runtime::spawn_blocking(move || work::load(&path))
                .await
                .map_err(|e| e.to_string())??;
            let first = opened.current().opened();
            {
                let mut project = state
                    .project
                    .lock()
                    .map_err(|_| "the app's state is broken")?;
                if !state.finish(ticket) {
                    return Ok(None);
                }
                *project = Some(opened);
            }
            worked_on(window.app_handle(), saved);
            return Ok(Some(OpenedFiles {
                opened: first,
                failed: Vec::new(),
            }));
        }
    }
    let groups = project::group(paths);
    if groups.is_empty() {
        return Err("no file given".into());
    }
    let go_on = wanted.clone();
    let (docs, failed) = tauri::async_runtime::spawn_blocking(move || {
        let mut docs = Vec::new();
        let mut failed = Vec::new();
        let count = groups.len();
        for (index, inputs) in groups.into_iter().enumerate() {
            let name = inputs[0]
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // `of`: how much of this part is done.
            let tell = |what: String, of: f64| {
                let message = if count > 1 {
                    format!("Part {} of {count}, {name}: {what}", index + 1)
                } else {
                    what
                };
                progress(&window, message, Some((index as f64 + of) / count as f64));
            };
            if !go_on() {
                break;
            }
            if work::is_work(&inputs[0]) {
                match work::load(&inputs[0]) {
                    Ok(saved) => docs.extend(saved.into_docs()),
                    Err(e) => failed.push(format!("{name}: {e}")),
                }
                continue;
            }
            tell("Opening the pages".to_string(), 0.0);
            let next = |page: usize, pages: usize| {
                let on = go_on();
                if on {
                    let of = page as f64 / pages as f64;
                    tell(format!("Reading page {} of {pages}", page + 1), of);
                }
                on
            };
            match transcribr_pipeline::recognize_while(&inputs, next, |_, _| {}) {
                Ok(None) => break,
                Ok(Some(pages)) if !pages.is_empty() => docs.push(Doc::new(inputs, &pages)),
                Ok(Some(_)) => failed.push(format!("{name}: the file has no pages")),
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        (docs, failed)
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut project = state
        .project
        .lock()
        .map_err(|_| "the app's state is broken")?;
    if docs.is_empty() {
        return Err(failed.join("; "));
    }
    if !state.finish(ticket) {
        return Ok(None);
    }
    let project = match project.as_mut() {
        Some(open) if add => open,
        _ => project.insert(Project::default()),
    };
    let before = project.state();
    project.add(docs);
    project.remember(before);
    Ok(Some(OpenedFiles {
        opened: project.current().opened(),
        failed,
    }))
}

/// Gives up on the files being read in this window. False if it's too late:
/// they are there.
#[tauri::command]
fn cancel_open(state: Here) -> bool {
    state.reading.swap(0, Ordering::SeqCst) != 0
}

/// The parts of the score, from the top.
#[tauri::command]
fn parts(state: Here) -> Result<ProjectView, String> {
    state.with_project(|project| Ok(project.view()))
}

/// Goes to another part.
#[tauri::command]
fn select_part(state: Here, index: usize) -> Result<Opened, String> {
    state.with_project(|project| {
        project.select(index)?;
        Ok(project.current().opened())
    })
}

/// Keeps where someone is in the selected part and, while they check its
/// bars, those as they are, not finished with.
#[tauri::command]
fn keep_part(state: Here, structure: Option<Structure>, place: Place) -> Result<(), String> {
    state.change(|project| {
        let doc = project.current();
        doc.place = Some(place);
        if structure.is_some_and(|s| doc.keep_bars(s)) {
            project.changed();
        }
        Ok(())
    })
}

#[tauri::command]
fn move_part(state: Here, from: usize, to: usize) -> Result<ProjectView, String> {
    state.change(|project| {
        project.move_part(from, to)?;
        Ok(project.view())
    })
}

/// Takes a part out of the score (not the last one).
#[tauri::command]
fn remove_part(state: Here, index: usize) -> Result<ProjectView, String> {
    state.change(|project| {
        project.remove(index)?;
        Ok(project.view())
    })
}

/// Makes a part more pages of the part above it, which is then selected.
#[tauri::command]
fn join_part(state: Here, index: usize) -> Result<Opened, String> {
    state.change(|project| {
        project.join(index)?;
        Ok(project.current().opened())
    })
}

/// Makes the pages of a part from `page` on a part of their own, which is
/// then selected.
#[tauri::command]
fn split_part(state: Here, index: usize, page: usize) -> Result<Opened, String> {
    state.change(|project| {
        project.split(index, page)?;
        Ok(project.current().opened())
    })
}

/// Where the selected part differs from what the other parts say.
#[tauri::command]
fn disagreements(state: Here) -> Result<Vec<Disagreement>, String> {
    state.with_project(|project| Ok(project.disagreements()))
}

/// A page of a part as PNG, sent as raw bytes rather than JSON.
#[tauri::command]
fn page_image(state: Here, index: usize) -> Result<Response, String> {
    state.with_doc(|doc| {
        let png = doc.pages.get(index).ok_or("no such page")?;
        Ok(Response::new(png.to_vec()))
    })
}

/// A page as it was scanned, before it was put straight, as PNG.
#[tauri::command]
fn page_original(state: Here, index: usize) -> Result<Response, String> {
    state.with_doc(|doc| {
        let png = doc.original(index).ok_or("no such page")?;
        Ok(Response::new(png.to_vec()))
    })
}

/// Puts a page straight as `adjust` says and reads it again. Returns the
/// document as newly opened, its bars to be checked.
#[tauri::command]
async fn adjust_page(state: Here, index: usize, adjust: Adjust) -> Result<Opened, String> {
    let _turn = state.correcting.lock().await;
    let (id, original) = state.with_doc::<_, String>(|doc| {
        if doc.exact.get(index) != Some(&false) {
            return Err("this page isn't a picture".into());
        }
        let original = doc.original(index).ok_or("no such page")?;
        Ok((doc.id, original.clone()))
    })?;
    // Not while holding the project: this takes seconds.
    let (read, adjust) = tauri::async_runtime::spawn_blocking(move || {
        doc::read_adjusted(&original, &adjust).map(|read| (read, adjust))
    })
    .await
    .map_err(|e| e.to_string())??;
    state.change_doc(|doc| {
        if doc.id != id {
            return Err("the part changed while the page was being read: try again".to_string());
        }
        doc.replace_page(index, &read, adjust)?;
        Ok(doc.opened())
    })
}

/// Takes a reading; returns the measures still flagged.
#[tauri::command]
fn choose(
    state: Here,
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
    state: Here,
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
    /// Whether a hairpin goes on into it, and out of it.
    hairpins: (bool, bool),
}

impl From<transcribr_pipeline::PlacedSnippet> for PlacedSnippet {
    fn from(placed: transcribr_pipeline::PlacedSnippet) -> PlacedSnippet {
        PlacedSnippet {
            snippet: placed.snippet.into(),
            bars: placed.bars,
            clef: placed.clef,
            key: placed.key,
            time: placed.time,
            hairpins: placed.hairpins,
        }
    }
}

/// One measure as the score has it now, for drawing it over the scan.
#[tauri::command]
fn placed_musicxml(state: Here, part: usize, measure: usize) -> Result<PlacedSnippet, String> {
    state.with_doc(|doc| {
        let placed = transcribr_pipeline::placed_musicxml(&doc.session, part, measure)
            .ok_or_else(|| "no such measure".to_string())?;
        Ok(placed.into())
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

/// A bar being written by hand, as notation, or why it can't be.
#[derive(Serialize)]
struct DraftView {
    snippet: Option<PlacedSnippet>,
    /// With a snippet: it's too short, and drawn filled up with rests.
    error: Option<EditError>,
}

/// Bars next to each other being written by hand.
#[tauri::command]
fn draft_bars(state: Here, part: usize, bars: Vec<DraftBar>) -> Result<Vec<DraftView>, String> {
    state.with_doc(|doc| {
        let view = |drafted: Drafted| match drafted.drawn {
            Ok(snippet) => DraftView {
                snippet: Some(snippet.into()),
                error: drafted.short.map(EditError::Reading),
            },
            Err(e) => DraftView {
                snippet: None,
                error: Some(e.into()),
            },
        };
        Ok(doc.draft(part, &bars).into_iter().map(view).collect())
    })
}

#[derive(Serialize)]
struct Edited {
    /// The index of each bar's reading in its measure.
    readings: Vec<usize>,
    flagged: Vec<(usize, usize)>,
}

/// Takes bars written by hand: all of them, or none.
#[tauri::command]
fn edit_bars(state: Here, part: usize, bars: Vec<EditedBar>) -> Result<Edited, EditError> {
    state.change_doc(|doc| {
        Ok(Edited {
            readings: doc.edit(part, bars)?,
            flagged: doc.session.flagged(),
        })
    })
}

/// Makes a measure play the same as another; returns the measures still
/// flagged.
#[tauri::command]
fn link(
    state: Here,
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
fn unlink(state: Here, part: usize, measure: usize) -> Result<Vec<(usize, usize)>, String> {
    state.change_doc(|doc| {
        doc.session
            .unlink(part, measure)
            .map_err(|e| e.to_string())?;
        Ok(doc.session.flagged())
    })
}

/// The other measures of a part that look like this one.
#[tauri::command]
fn lookalikes(state: Here, part: usize, measure: usize) -> Result<Vec<usize>, String> {
    state.with_doc(|doc| Ok(doc.session.lookalikes(part, measure)))
}

/// A measure's dynamics, hairpins, rehearsal and tempo marks and text.
#[tauri::command]
fn markings(state: Here, part: usize, measure: usize) -> Result<BarMarkings, String> {
    state.with_doc(|doc| {
        doc.session
            .markings(part, measure)
            .map_err(|e| e.to_string())
    })
}

/// Replaces a measure's markings; returns them as they now are.
#[tauri::command]
fn set_markings(
    state: Here,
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
    window: WebviewWindow,
    state: Here,
    structure: Structure,
) -> Result<Opened, String> {
    let _turn = state.correcting.lock().await;
    let (id, lines, pages) = state.with_doc::<_, String>(|doc| {
        let lines = doc.to_reread(&structure);
        let pages: BTreeMap<usize, Arc<[u8]>> = lines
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
                progress(&window, message, Some(line as f64 / count as f64));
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
    state: Here,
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

/// The staves that can be seen on a page of a part, read or not.
#[tauri::command]
async fn staves_seen(state: Here, index: usize) -> Result<missed::SeenPage, String> {
    let page = state.with_doc(|doc| Ok::<_, String>(missed::Page::of(doc, index)))?;
    let page = page.ok_or("no such page")?;
    tauri::async_runtime::spawn_blocking(move || page.look())
        .await
        .map_err(|e| e.to_string())
}

/// Sets what a part (of a single-part sheet) is played on; `None` leaves
/// it unnamed at concert pitch. Returns the name as stored.
#[tauri::command]
fn set_instrument(
    state: Here,
    part: usize,
    name: Option<String>,
) -> Result<Option<&'static str>, String> {
    state.change(|project| {
        let name = project.part(part)?.set_instrument(name.as_deref())?;
        project.changed();
        Ok(name)
    })
}

/// What a part can be played on, and how it can sound.
#[derive(Serialize)]
struct Choices {
    instruments: Vec<InstrumentChoice>,
    transpositions: Vec<TranspositionChoice>,
}

#[derive(Serialize)]
struct InstrumentChoice {
    name: &'static str,
    /// The transposition it usually has.
    usual: Option<&'static str>,
}

#[derive(Serialize)]
struct TranspositionChoice {
    name: &'static str,
    label: &'static str,
}

#[tauri::command]
fn instruments() -> Choices {
    use transcribr_pipeline::instrument::{names, parse, transpositions, usual_transposition};
    Choices {
        instruments: names()
            .map(|name| InstrumentChoice {
                name,
                usual: usual_transposition(parse(name)),
            })
            .collect(),
        transpositions: transpositions()
            .map(|(name, label)| TranspositionChoice { name, label })
            .collect(),
    }
}

/// Who plays each part of the score, from the top.
#[tauri::command]
fn players(state: Here) -> Result<Vec<PlayerView>, String> {
    state.with_project(|project| {
        project.refresh();
        Ok(project.players())
    })
}

/// Sets who plays a part; without a name it's called after its instrument.
#[tauri::command]
fn set_player(
    state: Here,
    doc: usize,
    part: usize,
    player: Player,
) -> Result<Vec<PlayerView>, String> {
    state.change(|project| {
        project.part(doc)?.set_player(part, &player)?;
        project.changed();
        project.refresh();
        Ok(project.players())
    })
}

/// What exporting the score makes.
#[derive(Serialize)]
struct Plan {
    making: Making,
    files: Vec<PlannedFile>,
    mended: Vec<String>,
}

#[derive(Serialize)]
struct PlannedFile {
    /// Without an extension.
    name: String,
    parts: Vec<String>,
    bars: usize,
    /// Where its parts don't agree.
    warnings: Vec<String>,
}

/// What exporting the score makes, after changing how if `making` says.
#[tauri::command(async)]
fn export_plan(state: Here, making: Option<Making>) -> Result<Plan, String> {
    state.with_project(|project| {
        if let Some(making) = making {
            project.set_making(making);
        }
        let output = project.write()?;
        // With an extension, so that a full stop in the title isn't one.
        let paths = output.paths(Path::new(&format!("{}.mscz", project.title())));
        let name = |p: &PathBuf| p.file_stem().map(|n| n.to_string_lossy().into_owned());
        let names = paths.iter().map(|p| name(p).unwrap_or_default());
        Ok(Plan {
            making: project.making,
            mended: output.mended,
            files: output
                .files
                .into_iter()
                .zip(names)
                .map(|(file, name)| PlannedFile {
                    name,
                    parts: file.parts,
                    bars: file.bars,
                    warnings: file.warnings,
                })
                .collect(),
        })
    })
}

#[derive(Serialize)]
struct Exported {
    /// At least one.
    paths: Vec<PathBuf>,
    /// The parts whose music failed verification, and that are blank for
    /// that reason.
    blank: Vec<String>,
    /// Where the parts don't agree.
    warnings: Vec<String>,
    /// What was done to parts so that they fit with the others.
    mended: Vec<String>,
    /// What else didn't go as set.
    note: Option<String>,
}

/// The template set for MuseScore files, or why it can't be used.
fn template(app: &AppHandle) -> (Option<Template>, Option<String>) {
    let Some(path) = app.state::<AppState>().settings().template.clone() else {
        return (None, None);
    };
    match Template::read(&path) {
        Ok(template) => (Some(template), None),
        Err(e) => {
            let note = format!("The template wasn't used: {}: {e}.", path.display());
            (None, Some(note))
        }
    }
}

/// Asks where to save, then writes the score there (MusicXML, `.mxl` or
/// `.mscz`, by the file name).
#[tauri::command]
async fn export(window: WebviewWindow, state: Here) -> Result<Option<Exported>, String> {
    save_score(&window, &state, false).await
}

/// [`export`], or with `musescore` as a MuseScore file.
async fn save_score(
    window: &WebviewWindow,
    state: &Here,
    musescore: bool,
) -> Result<Option<Exported>, String> {
    let app = window.app_handle();
    let (title, folder) =
        state.with_project::<_, String>(|project| Ok((project.title(), project.folder())))?;
    let save_as = app.state::<AppState>().settings().save_as;
    let mut types = vec![("MusicXML", "musicxml"), ("Compressed MusicXML", "mxl")];
    let mscz = ("MuseScore", "mscz");
    if musescore {
        types = vec![mscz];
    } else {
        // The first is the one offered.
        let at = if save_as == SaveAs::Musescore { 0 } else { 2 };
        types.insert(at, mscz);
    }
    let mut dialog = app
        .dialog()
        .file()
        .set_parent(window)
        .set_title("Save the score")
        .set_file_name(format!("{title}.{}", types[0].1));
    for (name, extension) in &types {
        dialog = dialog.add_filter(*name, &[*extension]);
    }
    if let Some(folder) = folder {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let mut path = path.into_path().map_err(|e| e.to_string())?;
    if musescore
        && !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mscz"))
    {
        path.as_mut_os_string().push(".mscz");
    }
    let output = state.with_project(Project::write)?;
    let paths = output.paths(&path);
    // The dialog has asked about the one it was given.
    let there: Vec<String> = paths
        .iter()
        .filter(|p| **p != path && p.exists())
        .filter_map(|p| p.file_name())
        .map(|n| format!("“{}”", n.to_string_lossy()))
        .collect();
    if !there.is_empty() && !replaces(window, &there) {
        return Ok(None);
    }
    let Output {
        files,
        mended,
        blank,
        changes,
        ..
    } = output;
    let warnings = files.iter().flat_map(|f| f.warnings.clone()).collect();
    // Not while holding the project: a big score takes a moment.
    let to: Vec<(PathBuf, String)> = paths
        .iter()
        .cloned()
        .zip(files.into_iter().map(|f| f.musicxml))
        .collect();
    let handle = app.clone();
    let note = tauri::async_runtime::spawn_blocking(move || save_files(&handle, &to))
        .await
        .map_err(|e| e.to_string())??;
    state.with_project(|project| {
        project.saved_as(paths.clone(), changes);
        Ok(Some(Exported {
            paths,
            blank,
            warnings,
            mended,
            note,
        }))
    })
}

/// Asks whether to replace the files called `names`.
fn replaces(window: &WebviewWindow, names: &[String]) -> bool {
    let title = match names {
        [one] => format!("{one} is there already. Replace it?"),
        several => format!(
            "{} of the files are there already. Replace them?",
            several.len()
        ),
    };
    window
        .dialog()
        .message(format!(
            "The score is saved in several files. These would be replaced: {}.",
            names.join(", ")
        ))
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Replace".into(),
            "Cancel".into(),
        ))
        .parent(window)
        .blocking_show()
}

/// Saves each score at its path. Returns what didn't go as set.
fn save_files(app: &AppHandle, files: &[(PathBuf, String)]) -> Result<Option<String>, String> {
    let is_mscz = |p: &Path| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mscz"))
    };
    let (template, note) = if files.iter().any(|(to, _)| is_mscz(to)) {
        template(app)
    } else {
        (None, None)
    };
    let mut notes: Vec<String> = note.into_iter().collect();
    for (to, musicxml) in files {
        let left_out = transcribr_pipeline::merge::save(musicxml, to, false, template.as_ref())
            .map_err(|e| format!("couldn't save {e}"))?;
        if !left_out.is_empty() {
            let file = match files {
                [_] => "the file".to_string(),
                _ => to.file_name().unwrap_or_default().to_string_lossy().into(),
            };
            notes.push(format!("Left out of {file}: {}.", left_out.join(", ")));
        }
    }
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

/// Saves the work so far, to go on with later: where it was saved
/// before, or where the person says if it hasn't been. Returns the file,
/// or `None` if they changed their mind.
#[tauri::command]
async fn save_work(window: WebviewWindow, state: Here) -> Result<Option<PathBuf>, String> {
    let saved = save_work_of(&window, &state);
    if !matches!(saved, Ok(Some(_))) {
        stay(window.app_handle());
    }
    saved
}

fn save_work_of(window: &WebviewWindow, state: &Here) -> Result<Option<PathBuf>, String> {
    let app = window.app_handle();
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
    only_here(window, &path)?;
    let saved = state.with_project(|project| {
        let saved = work::save(project, &path);
        // If it can't be saved there, the next try asks where.
        project.file = saved.is_ok().then(|| path.clone());
        saved.map(|()| path)
    })?;
    worked_on(app, &saved);
    Ok(Some(saved))
}

/// The window says whether it has work that isn't saved. It knows of
/// changes that haven't come here yet: bars being checked, a bar being
/// written.
#[tauri::command]
fn set_unsaved(window: WebviewWindow, state: Here, unsaved: bool) {
    state.unsaved.store(unsaved, Ordering::Relaxed);
    if !unsaved {
        forget_copy(window.app_handle(), window.label(), &state);
    }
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
async fn ask_unsaved(window: WebviewWindow, state: Here, writing: bool) -> Result<Leave, String> {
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
    let answer = answer.into();
    if answer == Leave::Cancel {
        stay(window.app_handle());
    }
    Ok(answer)
}

/// Closes the window without asking (again).
#[tauri::command]
fn close_window(window: WebviewWindow, state: Here) -> Result<(), String> {
    state.unsaved.store(false, Ordering::Relaxed);
    let app = window.app_handle();
    forget_copy(app, window.label(), &state);
    let quitting = app.state::<AppState>().quitting.load(Ordering::Relaxed);
    window.close().map_err(|e| e.to_string())?;
    if quitting && !ask_first(app) {
        app.exit(0);
    }
    Ok(())
}

/// Someone changed their mind about quitting.
fn stay(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.quitting.store(false, Ordering::Relaxed);
}

/// With unsaved work in some window, has it ask about that (it then calls
/// [`close_window`], which goes on to the next) and returns true: don't
/// quit yet.
fn ask_first(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let mut unsaved: Vec<WebviewWindow> = app
        .webview_windows()
        .into_values()
        .filter(|w| state.work(w.label()).unsaved.load(Ordering::Relaxed))
        .collect();
    // The one in front first.
    unsaved.sort_by_key(|w| !w.is_focused().unwrap_or(false));
    let ask = unsaved.first();
    state.quitting.store(ask.is_some(), Ordering::Relaxed);
    if let Some(window) = ask {
        ask_in(window);
    }
    ask.is_some()
}

/// Has `window` ask about its unsaved work.
fn ask_in(window: &WebviewWindow) {
    // The question is shown on the window, so it has to be seen.
    windows::show(window);
    let _ = window.emit_to(window.label(), "closing", ());
}

fn on_window_event(window: &Window, event: &WindowEvent) {
    let app = window.app_handle();
    let state = app.state::<AppState>();
    match event {
        WindowEvent::CloseRequested { api, .. }
            if state.work(window.label()).unsaved.load(Ordering::Relaxed) =>
        {
            // This window alone, whatever was asked before.
            stay(app);
            api.prevent_close();
            if let Some(window) = app.get_webview_window(window.label()) {
                ask_in(&window);
            }
        }
        WindowEvent::Destroyed => {
            state.works().remove(window.label());
        }
        _ => {}
    }
}

/// Opens the score in MuseScore: the saved file if nothing has changed
/// since it was saved, else after asking where to save it. (Not a copy in
/// a temporary folder: what is done to that in MuseScore would be lost.)
#[tauri::command]
async fn open_in_musescore(window: WebviewWindow, state: Here) -> Result<Option<Exported>, String> {
    if musescore::find().is_none() {
        return Err("couldn't find MuseScore: say where it is in Settings".into());
    }
    let saved = state.with_project::<_, String>(|project| Ok(project.saved()))?;
    let exported = if saved.is_empty() {
        save_score(&window, &state, true).await?
    } else {
        Some(Exported {
            paths: saved,
            blank: Vec::new(),
            warnings: Vec::new(),
            mended: Vec::new(),
            note: None,
        })
    };
    for path in exported.iter().flat_map(|e| &e.paths) {
        musescore::open(path)?;
    }
    Ok(exported)
}

/// An error, with the window that has it shown, if the work saved at `path`
/// is open in another window: each would save over the other's.
fn only_here(window: &WebviewWindow, path: &Path) -> Result<(), String> {
    let app = window.app_handle();
    let Some(other) = app.state::<AppState>().has_open(path, window.label()) else {
        return Ok(());
    };
    if let Some(other) = app.get_webview_window(&other) {
        windows::show(&other);
    }
    Err("it is open in another window".into())
}

/// Opens a window with `paths` in it, or an empty one. Saved work that is
/// open already is shown where it is.
#[tauri::command]
async fn new_window(window: WebviewWindow, paths: Vec<PathBuf>) -> Result<(), String> {
    if let [saved] = &paths[..] {
        if work::is_work(saved) && only_here(&window, saved).is_err() {
            return Ok(());
        }
    }
    windows::open(window.app_handle(), paths).map_err(|e| e.to_string())
}

/// The settings, and what there is to know about them.
#[derive(Clone, Serialize)]
struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    /// The MuseScore there is.
    found_musescore: Option<PathBuf>,
    /// The template isn't where it was.
    template_missing: bool,
}

fn view_of(settings: &Settings) -> SettingsView {
    let mut settings = settings.clone();
    settings.recent.retain(|path| path.is_file());
    SettingsView {
        found_musescore: musescore::find(),
        template_missing: settings.template.as_ref().is_some_and(|t| !t.is_file()),
        settings,
    }
}

/// Changes the settings, saves them and tells every window.
fn change_settings(
    app: &AppHandle,
    change: impl FnOnce(&mut Settings),
) -> Result<SettingsView, String> {
    let state = app.state::<AppState>();
    let (settings, saved) = {
        // Held while saving, so that the last change is the one that stays.
        let mut settings = state.settings();
        let before = settings.clone();
        change(&mut settings);
        if settings.appearance != before.appearance || settings.musescore != before.musescore {
            apply(app, &settings);
        }
        let saved = settings_file(app).and_then(|path| settings.save(&path));
        (settings.clone(), saved)
    };
    let view = view_of(&settings);
    let _ = app.emit("settings", view.clone());
    saved.map(|()| view)
}

fn settings_file(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(folder.join("settings.json"))
}

fn apply(app: &AppHandle, settings: &Settings) {
    app.set_theme(windows::theme(settings));
    musescore::choose(settings.musescore.clone());
}

/// Notes that `path` was opened or saved last. It isn't worth an error
/// that it couldn't be.
fn worked_on(app: &AppHandle, path: &Path) {
    if let Err(e) = change_settings(app, |settings| settings.worked_on(path)) {
        eprintln!("{e}");
    }
}

#[tauri::command]
fn settings(app: AppHandle) -> SettingsView {
    view_of(&app.state::<AppState>().settings())
}

#[tauri::command]
fn set_appearance(app: AppHandle, appearance: Appearance) -> Result<SettingsView, String> {
    change_settings(&app, |settings| settings.appearance = appearance)
}

#[tauri::command]
fn set_save_as(app: AppHandle, save_as: SaveAs) -> Result<SettingsView, String> {
    change_settings(&app, |settings| settings.save_as = save_as)
}

#[tauri::command]
fn set_keys(app: AppHandle, keys: BTreeMap<String, String>) -> Result<SettingsView, String> {
    change_settings(&app, |settings| settings.keys = keys)
}

/// Asks for the template, or with `clear` goes without one. `None` if they
/// changed their mind.
#[tauri::command]
async fn pick_template(window: WebviewWindow, clear: bool) -> Result<Option<SettingsView>, String> {
    let app = window.app_handle();
    let template = if clear {
        None
    } else {
        let mut dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Choose a template for MuseScore files")
            .add_filter("MuseScore file or style", mscz::TEMPLATE_TYPES);
        // Where MuseScore keeps its own.
        let own = app.path().document_dir().ok();
        let own = own.map(|d| d.join("MuseScore4").join("Templates"));
        if let Some(folder) = own.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(folder);
        }
        let Some(path) = dialog.blocking_pick_file() else {
            return Ok(None);
        };
        let path = path.into_path().map_err(|e| e.to_string())?;
        Template::read(&path).map_err(|e| format!("that can't be a template: {e}"))?;
        Some(path)
    };
    change_settings(app, |settings| settings.template = template).map(Some)
}

/// Asks where MuseScore is, or with `clear` goes back to looking for it.
#[tauri::command]
async fn pick_musescore(
    window: WebviewWindow,
    clear: bool,
) -> Result<Option<SettingsView>, String> {
    let app = window.app_handle();
    let program = if clear {
        None
    } else {
        let dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Where is MuseScore?");
        let Some(path) = dialog.blocking_pick_file() else {
            return Ok(None);
        };
        let path = path.into_path().map_err(|e| e.to_string())?;
        if !musescore::is_there(&path) {
            return Err(format!("{} isn't a program", path.display()));
        }
        Some(path)
    };
    change_settings(app, |settings| settings.musescore = program).map(Some)
}

fn main() {
    // Anything that isn't an option is a file to open (macOS may add a
    // `-psn_…` process serial number to an app's arguments).
    let initial: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        .collect();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .setup(|app| {
            let state = app.state::<AppState>();
            if let Ok(path) = settings_file(app.handle()) {
                *state.settings() = Settings::load(&path);
            }
            match copies_folder(app.handle()).and_then(|folder| Store::new(&folder)) {
                Ok(store) => {
                    let _ = state.copies.set(store);
                    keep_copies(app.handle().clone());
                }
                Err(e) => eprintln!("unsaved work can't be copied: {e}"),
            }
            let settings = state.settings().clone();
            apply(app.handle(), &settings);
            windows::open(app.handle(), initial)?;
            #[cfg(target_os = "macos")]
            windows::menu(app.handle())?;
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
            cancel_open,
            recovered,
            open_recovered,
            discard_recovered,
            history,
            undo,
            parts,
            select_part,
            keep_part,
            move_part,
            remove_part,
            join_part,
            split_part,
            disagreements,
            page_image,
            page_original,
            adjust_page,
            choose,
            reading_musicxml,
            placed_musicxml,
            draft_bars,
            edit_bars,
            set_structure,
            find_bars,
            staves_seen,
            link,
            unlink,
            lookalikes,
            markings,
            set_markings,
            set_instrument,
            instruments,
            players,
            set_player,
            export_plan,
            export,
            save_work,
            set_unsaved,
            ask_unsaved,
            close_window,
            open_in_musescore,
            new_window,
            settings,
            set_appearance,
            set_save_as,
            set_keys,
            pick_template,
            pick_musescore,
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
