//! `cargo xtask model`: the learned detector's model, which isn't kept in
//! git. Each model is published as a GitHub release of its own, holding
//! only `detector.onnx` and its checksum; `crates/transcribr-app/models/detector.toml`
//! names the release the code at this commit goes with, and its hash.
//!
//! - `fetch` downloads that model to `crates/transcribr-app/models/`, where
//!   the app's builds pick it up (`--config tauri.model.json`).
//! - `release` publishes a new model and points `detector.toml` at it.

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::sha256_hex;

const PIN: &str = "crates/transcribr-app/models/detector.toml";
const MODEL: &str = "crates/transcribr-app/models/detector.onnx";

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// Download the model detector.toml names, check its hash, and put it in
    /// crates/transcribr-app/models/ (does nothing if it's already there).
    Fetch,
    /// Publish a model as a new GitHub release with only the model and its
    /// checksum, and point detector.toml at it. Commit detector.toml after.
    Release {
        /// The exported model (`ml/export.py`).
        model: PathBuf,
        /// The release's tag, such as `detector-2`.
        #[arg(long)]
        tag: String,
    },
}

/// `detector.toml`: which release holds the model, and its SHA-256.
#[derive(Deserialize, Serialize)]
struct Pin {
    release: String,
    sha256: String,
}

pub fn run(args: Args) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask has no parent folder")?;
    match args.cmd {
        Cmd::Fetch => fetch(root),
        Cmd::Release { model, tag } => release(root, &model, &tag),
    }
}

fn read_pin(root: &Path) -> Result<Pin> {
    let path = root.join(PIN);
    let text = fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))?;
    toml::from_str(&text).with_context(|| format!("reading {path:?}"))
}

fn fetch(root: &Path) -> Result<()> {
    let pin = read_pin(root)?;
    let model = root.join(MODEL);
    if fs::read(&model).is_ok_and(|bytes| sha256_hex(&bytes) == pin.sha256) {
        println!("{MODEL} is already release {}", pin.release);
        return Ok(());
    }
    let part = model.with_extension("onnx.part");
    let _ = fs::remove_file(&part);
    download(root, &pin.release, &part)?;
    let got = sha256_hex(&fs::read(&part)?);
    if got != pin.sha256 {
        let _ = fs::remove_file(&part);
        bail!(
            "release {}'s detector.onnx has hash {got}, but {PIN} expects {}",
            pin.release,
            pin.sha256
        );
    }
    fs::rename(&part, &model)?;
    println!("fetched release {} to {MODEL}", pin.release);
    Ok(())
}

/// Downloads `detector.onnx` from release `tag` of this repository to `to`:
/// with `gh` if it's installed (which also reaches a private repository),
/// else from the release's public URL with curl.
fn download(root: &Path, tag: &str, to: &Path) -> Result<()> {
    let gh = Command::new("gh")
        .current_dir(root)
        .args([
            "release",
            "download",
            tag,
            "--pattern",
            "detector.onnx",
            "--output",
        ])
        .arg(to)
        .status();
    match gh {
        Ok(status) if status.success() => return Ok(()),
        Ok(_) => bail!("gh couldn't download detector.onnx from release {tag}"),
        Err(_) => {} // no gh
    }
    let url = format!(
        "https://github.com/{}/releases/download/{tag}/detector.onnx",
        github_repo(root)?
    );
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(to)
        .arg(&url)
        .status()
        .context("running curl")?;
    ensure!(status.success(), "couldn't download {url}");
    Ok(())
}

/// `owner/name` of the GitHub repository `origin` points at.
fn github_repo(root: &Path) -> Result<String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["remote", "get-url", "origin"])
        .output()
        .context("running git")?;
    let url = String::from_utf8(out.stdout)?;
    let url = url.trim();
    let repo = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .with_context(|| format!("origin ({url}) isn't on GitHub"))?;
    Ok(repo.trim_end_matches(".git").to_string())
}

fn release(root: &Path, model: &Path, tag: &str) -> Result<()> {
    let bytes = fs::read(model).with_context(|| format!("reading {model:?}"))?;
    let sha256 = sha256_hex(&bytes);
    // The assets must be named detector.onnx whatever the file is called.
    let dir = std::env::temp_dir().join(format!("transcribr-{tag}"));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("detector.onnx"), &bytes)?;
    fs::write(
        dir.join("detector.onnx.sha256"),
        format!("{sha256}  detector.onnx\n"),
    )?;
    let notes = format!(
        "The learned symbol detector for transcribr, licensed like transcribr \
         itself (AGPL-3.0-or-later; see NOTICE.md).\n\n\
         The app's installers bring it along. To use it with the command-line \
         tool, put `detector.onnx` in transcribr's data folder (on macOS \
         `~/Library/Application Support/transcribr/`, on Windows \
         `%APPDATA%\\transcribr\\`), or point `TRANSCRIBR_DETECTOR` at it.\n\n\
         SHA-256: `{sha256}`"
    );
    let status = Command::new("gh")
        .current_dir(root)
        .args(["release", "create", tag, "--title"])
        .arg(format!("Detector model ({tag})"))
        .args(["--notes", &notes, "--latest=false"])
        .arg(dir.join("detector.onnx"))
        .arg(dir.join("detector.onnx.sha256"))
        .status()
        .context("running gh")?;
    let _ = fs::remove_dir_all(&dir);
    ensure!(status.success(), "gh couldn't create release {tag}");
    write_pin(
        root,
        &Pin {
            release: tag.to_string(),
            sha256,
        },
    )?;
    println!("published {tag}; commit {PIN}");
    Ok(())
}

fn write_pin(root: &Path, pin: &Pin) -> Result<()> {
    let header = "# The detector's model that goes with this commit: a GitHub release\n\
                  # holding only detector.onnx and its checksum. `cargo xtask model fetch`\n\
                  # downloads it; `cargo xtask model release` publishes a new one.\n";
    fs::write(root.join(PIN), format!("{header}{}", toml::to_string(pin)?))?;
    Ok(())
}
