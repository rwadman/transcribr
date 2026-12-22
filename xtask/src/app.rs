//! `cargo xtask app`: build the desktop app, install it where this system
//! keeps its apps, and start it. The models this commit goes with are
//! downloaded first, unless they're there, and built into the app.
//!
//! - macOS: the `.app` bundle goes to /Applications. An installed copy that
//!   is running is asked to quit first: otherwise `open` would just bring
//!   the old one to the front.
//! - Windows: the NSIS installer is run silently, for the current user. It
//!   would end a running copy without asking about unsaved work, so nothing
//!   is installed while there is one.
//! - Linux: the `.deb` or `.rpm` package is installed with `sudo`. On a
//!   system with neither apt nor dnf the app is started from the build
//!   directory.
//!
//! The system is told apart with `cfg!`, not `#[cfg]`, so that all of this is
//! compiled, and can break, on every one of them.

use anyhow::{bail, ensure, Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::{model, util};

/// The app's executable.
const EXE: &str = "transcribr-app";
/// Where the app goes on macOS.
const MAC_APP: &str = "/Applications/transcribr.app";

#[derive(clap::Args, Default)]
pub struct Args {
    /// Sheets to open in the app.
    files: Vec<PathBuf>,
}

pub fn run(args: Args) -> Result<()> {
    // The app may be started in another folder than this one.
    let files = args
        .files
        .iter()
        .map(std::path::absolute)
        .collect::<std::io::Result<Vec<_>>>()?;

    if cfg!(target_os = "macos") {
        let bundle = build(Some("app"))?.join("macos/transcribr.app");
        install_macos(&bundle)?;
        exec(
            Command::new("open")
                .args(["-a", MAC_APP, "--args"])
                .args(&files),
        )
    } else if cfg!(windows) {
        let setup = newest(&build(Some("nsis"))?.join("nsis"), "exe")?;
        start(&install_windows(&setup)?, &files)
    } else if cfg!(target_os = "linux") {
        if on_path("apt-get") {
            let package = newest(&build(Some("deb"))?.join("deb"), "deb")?;
            // Without --reinstall, apt leaves a copy with the same version.
            exec(
                Command::new("sudo")
                    .args(["apt-get", "install", "--reinstall"])
                    .arg(package),
            )?;
            start(Path::new(EXE), &files)
        } else if on_path("dnf") {
            let package = newest(&build(Some("rpm"))?.join("rpm"), "rpm")?;
            install_rpm(&package)?;
            start(Path::new(EXE), &files)
        } else {
            build(None)?;
            let exe = util::target_dir().join("release").join(EXE);
            println!("found neither apt nor dnf: not installed, only built");
            println!("to install it, put {} on your PATH", exe.display());
            start(&exe, &files)
        }
    } else {
        bail!(
            "don't know how to install the app on {}",
            std::env::consts::OS
        )
    }
}

/// Builds the app, as the given kind of bundle. Returns the folder that
/// holds a folder for each kind.
fn build(bundle: Option<&str>) -> Result<PathBuf> {
    let dir = util::workspace().join("crates/transcribr-app");
    ensure!(
        has_tauri(),
        "tauri-cli not found; `cargo xtask setup` installs it"
    );
    if !dir.join("node_modules").is_dir() {
        exec(Command::new(npm()).arg("ci").current_dir(&dir))?;
    }
    model::fetch_all(util::workspace())?;
    model::warn_of_own(util::workspace())?;
    let mut tauri = Command::new(cargo());
    tauri
        .args(["tauri", "build", "--config", "tauri.model.json"])
        .current_dir(&dir);
    match bundle {
        Some(kind) => tauri.args(["--bundles", kind]),
        None => tauri.arg("--no-bundle"),
    };
    exec(&mut tauri)?;
    Ok(util::target_dir().join("release").join("bundle"))
}

pub fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// On Windows npm is a batch file, which is only found by its full name.
pub fn npm() -> &'static str {
    if cfg!(windows) {
        "npm.cmd"
    } else {
        "npm"
    }
}

/// Whether Tauri's build tool is installed, in the version the app needs.
pub fn has_tauri() -> bool {
    Command::new(cargo())
        .args(["tauri", "--version"])
        .output()
        .is_ok_and(|out| out.stdout.starts_with(b"tauri-cli 2."))
}

fn install_macos(bundle: &Path) -> Result<()> {
    // Only the installed copy: one from `cargo tauri dev` can stay.
    let running = || -> Result<Vec<String>> {
        let out = Command::new("pgrep")
            .arg("-f")
            .arg(format!("^{MAC_APP}/Contents/MacOS/{EXE}"))
            .output()
            .context("running pgrep")?;
        let pids = String::from_utf8_lossy(&out.stdout);
        Ok(pids.split_whitespace().map(String::from).collect())
    };
    for pid in running()? {
        // It refuses to quit while it has unsaved work, and asks about it there.
        let quit = Command::new("osascript")
            .args(["-l", "JavaScript", "-e"])
            .arg(format!("Application({pid}).quit()"))
            .stdout(Stdio::null())
            .status()?;
        ensure!(
            quit.success(),
            "transcribr is still running, probably because it has unsaved work.\n\
             Save it there, then run this again. The installed app wasn't changed."
        );
    }
    while !running()?.is_empty() {
        std::thread::sleep(Duration::from_millis(200));
    }
    if Path::new(MAC_APP).exists() {
        std::fs::remove_dir_all(MAC_APP).with_context(|| format!("removing {MAC_APP}"))?;
    }
    exec(Command::new("ditto").arg(bundle).arg(MAC_APP))
}

/// Runs the installer, and returns the installed executable.
fn install_windows(setup: &Path) -> Result<PathBuf> {
    let exe = format!("{EXE}.exe");
    let tasks = Command::new("tasklist")
        .args(["/NH", "/FI", &format!("IMAGENAME eq {exe}")])
        .output()
        .context("running tasklist")?;
    ensure!(
        !String::from_utf8_lossy(&tasks.stdout).contains(&exe),
        "transcribr is running. Close it, then run this again. \
         The installed app wasn't changed."
    );
    exec(Command::new(setup).arg("/S"))?;
    let local = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA isn't set")?;
    Ok(PathBuf::from(local).join("transcribr").join(exe))
}

fn install_rpm(package: &Path) -> Result<()> {
    // `dnf install` leaves a copy with the same version, and `dnf reinstall`
    // wants there to be one.
    let name = Command::new("rpm")
        .arg("-qp")
        .arg(package)
        .output()
        .context("running rpm")?;
    let installed = Command::new("rpm")
        .arg("-q")
        .arg(String::from_utf8_lossy(&name.stdout).trim())
        .stdout(Stdio::null())
        .status()?
        .success();
    let action = if installed { "reinstall" } else { "install" };
    exec(Command::new("sudo").args(["dnf", action]).arg(package))
}

/// The last built of the files in `dir` with this extension: earlier
/// versions stay there.
fn newest(dir: &Path, extension: &str) -> Result<PathBuf> {
    std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .max_by_key(|path| path.metadata().and_then(|m| m.modified()).ok())
        .with_context(|| format!("the build left no .{extension} in {}", dir.display()))
}

pub fn on_path(program: &str) -> bool {
    let program = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .any(|dir| dir.join(&program).is_file())
}

/// Starts the app without waiting for it.
fn start(exe: &Path, files: &[PathBuf]) -> Result<()> {
    Command::new(exe)
        .args(files)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    Ok(())
}

/// Runs a command, and fails if it does.
pub fn exec(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .with_context(|| format!("running {name}"))?;
    ensure!(status.success(), "{name} failed: {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_built_installer_is_used() {
        let dir = std::env::temp_dir().join(format!("transcribr-newest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now();
        for (name, age) in [("a-0.9.0.deb", 60), ("b-0.10.0.deb", 5), ("c.txt", 0)] {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        let found = newest(&dir, "deb");
        let none = newest(&dir, "rpm");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.unwrap(), dir.join("b-0.10.0.deb"));
        assert!(none.is_err());
    }
}
