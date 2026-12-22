//! `--review`: hand the input over to the transcribr app, which opens
//! it for review. This is the only way the CLI opens a window.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The app's executable name.
const APP: &str = "transcribr-app";

/// Starts the app on `inputs` and returns without waiting for it.
pub fn open(inputs: &[PathBuf]) -> Result<(), String> {
    let app = find_app().ok_or_else(|| {
        format!(
            "can't find the transcribr app ({APP}); build it with \
             `cargo xtask app`, or set TRANSCRIBR_APP to its path"
        )
    })?;
    let inputs: Vec<PathBuf> = inputs
        .iter()
        .map(|i| std::path::absolute(i).unwrap_or_else(|_| i.clone()))
        .collect();
    Command::new(&app)
        .args(&inputs)
        .spawn()
        .map_err(|e| format!("can't start {}: {e}", app.display()))?;
    eprintln!("opened {} for review", display_list(&inputs));
    Ok(())
}

/// The app: `TRANSCRIBR_APP`, else next to this executable, else on the
/// `PATH`, else where it is installed on macOS and Windows (on Linux that is
/// on the `PATH`).
fn find_app() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TRANSCRIBR_APP") {
        return Some(PathBuf::from(path));
    }
    let exe = format!("{APP}{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|dir| dir.join(&exe)));
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(&exe));
    let installed = if cfg!(target_os = "macos") {
        Some(PathBuf::from("/Applications/transcribr.app/Contents/MacOS"))
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("transcribr"))
    } else {
        None
    }
    .map(|dir| dir.join(&exe));
    beside
        .into_iter()
        .chain(on_path)
        .chain(installed)
        .find(|p| is_file(p))
}

fn is_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file())
}

fn display_list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
