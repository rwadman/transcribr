//! The app's windows: each has a piece of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::PoisonError;

use tauri::{AppHandle, Manager, Theme, WebviewWindow, WebviewWindowBuilder};

use crate::settings::{Appearance, Settings};
use crate::AppState;

pub fn theme(settings: &Settings) -> Option<Theme> {
    match settings.appearance {
        Appearance::System => None,
        Appearance::Light => Some(Theme::Light),
        Appearance::Dark => Some(Theme::Dark),
    }
}

/// Brings a window to the front.
pub fn show(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// Opens a window like the one in `tauri.conf.json`, which opens `files`.
/// Not to be called in a command that isn't async: on Windows it would
/// wait forever.
pub fn open(app: &AppHandle, files: Vec<PathBuf>) -> tauri::Result<()> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let state = app.state::<AppState>();
    let mut config = app.config().app.windows[0].clone();
    // The labels in `capabilities/default.json`.
    if count > 0 {
        config.label = format!("work-{count}");
    }
    // Before the window can ask for them.
    let work = state.work(&config.label);
    *work.initial.lock().unwrap_or_else(PoisonError::into_inner) = files;
    // A little off the one in front, so that both are seen.
    let windows = app.webview_windows();
    let front = windows.values().find(|w| w.is_focused().unwrap_or(false));
    if let Some(front) = front.or_else(|| windows.values().next()) {
        if let (Ok(at), Ok(scale)) = (front.outer_position(), front.scale_factor()) {
            let at = at.to_logical::<f64>(scale);
            (config.x, config.y) = (Some(at.x + 28.0), Some(at.y + 28.0));
        }
    }
    let theme = theme(&state.settings());
    let built = WebviewWindowBuilder::from_config(app, &config)?
        .theme(theme)
        .build();
    if built.is_err() {
        state.works().remove(&config.label);
    }
    built.map(|_| ())
}

/// Adds the app's own entries to the usual menu. They show no keys: which
/// those are is set in the window, which also takes them.
#[cfg(target_os = "macos")]
pub fn menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::Emitter;

    let menu = Menu::default(app)?;
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let submenus = menu.items()?;
    let mut submenus = submenus.iter().filter_map(|i| i.as_submenu());
    if let Some(own) = submenus.next() {
        // After About.
        own.insert(&PredefinedMenuItem::separator(app)?, 1)?;
        own.insert(&item("settings", "Settings…")?, 2)?;
    }
    if let Some(file) = submenus.find(|m| m.text().is_ok_and(|t| t == "File")) {
        file.insert(&item("new_window", "New Window")?, 0)?;
        file.insert(&item("open", "Open…")?, 1)?;
        file.insert(&item("save", "Save Progress")?, 2)?;
        file.insert(&PredefinedMenuItem::separator(app)?, 3)?;
    }
    if let Some(edit) = menu
        .items()?
        .iter()
        .filter_map(|i| i.as_submenu())
        .find(|m| m.text().is_ok_and(|t| t == "Edit"))
    {
        // The usual ones only undo typing.
        for usual in edit.items()?.iter().take(2) {
            if usual.as_predefined_menuitem().is_some() {
                edit.remove(usual)?;
            }
        }
        edit.insert(&item("undo", "Undo")?, 0)?;
        edit.insert(&item("redo", "Redo")?, 1)?;
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        let windows = app.webview_windows();
        let front = windows.values().find(|w| w.is_focused().unwrap_or(false));
        // The window does it, as if by its key.
        if let Some(window) = front.or_else(|| windows.values().next()) {
            let _ = window.emit_to(window.label(), "menu", id);
        }
    });
    Ok(())
}
