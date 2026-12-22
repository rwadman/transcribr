//! `cargo xtask setup`: gets a checkout ready for work on transcribr. It
//! installs what is missing, and only names what is better installed by
//! hand (Node.js, MuseScore). Safe to run again; `--check` changes nothing.
//!
//! xtask is itself built with Rust and a C compiler, and on Linux with
//! OpenSSL, so those come first: see docs/building.md.

use anyhow::Result;
use std::process::{Command, Stdio};

use crate::app::{cargo, exec, has_tauri, npm, on_path};
use crate::{model, util};

/// The oldest Node.js the app's frontend is built with.
const NODE: u32 = 20;

/// What the app's webview and `cargo xtask xsd` need on Debian and Ubuntu.
const APT: &[&str] = &[
    "file",
    "libwebkit2gtk-4.1-dev",
    "libgtk-3-dev",
    "libayatana-appindicator3-dev",
    "librsvg2-dev",
    "libxdo-dev",
    "libxml2-utils",
];
/// The same on Fedora.
const DNF: &[&str] = &[
    "file",
    "webkit2gtk4.1-devel",
    "libappindicator-gtk3-devel",
    "librsvg2-devel",
    "libxdo-devel",
    "libxml2",
];

#[derive(clap::Args)]
pub struct Args {
    /// Only say what is missing.
    #[arg(long)]
    check: bool,
}

pub fn run(args: Args) -> Result<()> {
    prepare(args.check)?;
    println!("\nReady. In crates/transcribr-app, start the app with:");
    println!("  cargo tauri dev --config tauri.model.json");
    Ok(())
}

/// Installs what is missing, or with `check` only names it. Fails if
/// anything still is.
pub fn prepare(check: bool) -> Result<()> {
    let mut setup = Setup { check, missing: 0 };
    if cfg!(target_os = "linux") {
        setup.system_packages();
    }

    let node = node_version();
    match node {
        Some(version) if version >= NODE => println!("ok       Node.js {version}"),
        Some(version) => setup.by_hand(&format!(
            "Node.js {NODE} or later (this is {version}): https://nodejs.org"
        )),
        None => setup.by_hand(&format!("Node.js {NODE} or later: https://nodejs.org")),
    }

    setup.step("Tauri's build tool", has_tauri(), || {
        exec(Command::new(cargo()).args(["install", "tauri-cli", "--version", "^2", "--locked"]))
    });

    // npm leaves its own copy of the lock file behind, so an older one means
    // that the packages have changed since.
    let app = util::workspace().join("crates/transcribr-app");
    let modified = |file: &str| app.join(file).metadata().and_then(|m| m.modified()).ok();
    let packages = modified("node_modules/.package-lock.json") >= modified("package-lock.json");
    if packages || node.is_some_and(|version| version >= NODE) {
        setup.step("the frontend's npm packages", packages, || {
            exec(Command::new(npm()).arg("ci").current_dir(&app))
        });
    } else {
        setup.by_hand("the frontend's npm packages: run this again once Node.js is there");
    }

    setup.step(
        "the models for scans",
        model::is_fetched(util::workspace())?,
        || model::fetch_all(util::workspace()),
    );

    for (what, found) in [
        (
            "MuseScore 4, to open scores and for `cargo xtask round-trip`: https://musescore.org",
            transcribr_pipeline::musescore::find().is_some(),
        ),
        ("xmllint, for `cargo xtask xsd`", on_path("xmllint")),
    ] {
        println!("{} {what}", if found { "ok      " } else { "optional" });
    }

    if setup.missing > 0 {
        anyhow::bail!("{} missing (see above)", setup.missing);
    }
    Ok(())
}

struct Setup {
    check: bool,
    /// How many things are still missing.
    missing: usize,
}

impl Setup {
    /// Installs `what` unless it's there. A failure doesn't stop the steps
    /// after it.
    fn step(&mut self, what: &str, there: bool, install: impl FnOnce() -> Result<()>) {
        if there {
            println!("ok       {what}");
        } else if self.check {
            self.missing += 1;
            println!("missing  {what}");
        } else {
            println!("install  {what}");
            if let Err(e) = install() {
                self.missing += 1;
                println!("failed   {what}: {e:#}");
            }
        }
    }

    fn by_hand(&mut self, what: &str) {
        self.missing += 1;
        println!("missing  {what}");
    }

    fn system_packages(&mut self) {
        let what = "the system's libraries";
        if on_path("apt-get") {
            let there = succeeds(Command::new("dpkg").arg("-s").args(APT));
            self.step(what, there, || {
                exec(Command::new("sudo").args(["apt-get", "update"]))?;
                exec(Command::new("sudo").args(["apt-get", "install"]).args(APT))
            });
        } else if on_path("dnf") {
            let there = succeeds(Command::new("rpm").arg("-q").args(DNF));
            self.step(what, there, || {
                exec(Command::new("sudo").args(["dnf", "install"]).args(DNF))
            });
        } else {
            println!(
                "unknown  {what}: compare yours with \
                 https://v2.tauri.app/start/prerequisites/#linux"
            );
        }
    }
}

fn succeeds(command: &mut Command) -> bool {
    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The major version of the Node.js on the `PATH`.
fn node_version() -> Option<u32> {
    let out = Command::new("node").arg("--version").output().ok()?;
    major(&String::from_utf8_lossy(&out.stdout))
}

/// "v20.16.0" -> 20
fn major(version: &str) -> Option<u32> {
    version
        .trim()
        .strip_prefix('v')?
        .split('.')
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nodes_version() {
        assert_eq!(major("v20.16.0\n"), Some(20));
        assert_eq!(major("v8.1.0"), Some(8));
        assert_eq!(major(""), None);
    }
}
