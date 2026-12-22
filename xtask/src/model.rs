//! `cargo xtask model`: the learned detector's and the text reader's
//! models, which aren't kept in git. Each model is published as a GitHub
//! release of its own, holding only the model (`detector.onnx` or
//! `text.onnx`) and its checksum; `crates/transcribr-app/models/detector.toml`
//! and `text.toml` name the releases the code at this commit goes with, and
//! their hashes. The models that read titles and names are PaddleOCR's:
//! `ocr-find.toml` and `ocr-read.toml` say where its makers publish them.
//!
//! - `fetch` downloads those models to `crates/transcribr-app/models/`,
//!   where the app's builds pick them up (`--config tauri.model.json`).
//!   `cargo xtask app` and `install` do this themselves.
//! - `release` publishes a new model and points its `.toml` at it.

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::sha256_hex;

/// Where the models and their pins are.
const MODELS: &str = "crates/transcribr-app/models";

/// Which model.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Kind {
    /// The learned symbol detector (`ml/export.py`).
    Detector,
    /// The text reader (`ml/export_text.py`).
    Text,
    /// PaddleOCR's text detection.
    #[value(skip)]
    OcrFind,
    /// PaddleOCR's text recognition.
    #[value(skip)]
    OcrRead,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Detector, Kind::Text, Kind::OcrFind, Kind::OcrRead];

    /// The model's name: its file is `<name>.onnx`, its pin `<name>.toml`.
    fn name(self) -> &'static str {
        match self {
            Kind::Detector => "detector",
            Kind::Text => "text",
            Kind::OcrFind => "ocr-find",
            Kind::OcrRead => "ocr-read",
        }
    }

    fn file(self) -> String {
        format!("{}.onnx", self.name())
    }

    /// The pin, relative to the repository.
    fn pin(self) -> String {
        format!("{MODELS}/{}.toml", self.name())
    }

    /// The model, relative to the repository.
    fn model(self) -> String {
        format!("{MODELS}/{}", self.file())
    }

    /// How the release calls it.
    fn title(self) -> &'static str {
        match self {
            Kind::Detector => "Detector model",
            Kind::Text => "Text reader model",
            Kind::OcrFind | Kind::OcrRead => "Title reader model",
        }
    }

    /// What the release says it is.
    fn about(self) -> &'static str {
        match self {
            Kind::Detector => "The learned symbol detector",
            Kind::Text => {
                "The text reader (chord symbols, rehearsal and tempo marks, other text on scans)"
            }
            Kind::OcrFind | Kind::OcrRead => "Part of the reader of titles and names on scans",
        }
    }

    /// The variable that points the command-line tool at another model.
    fn variable(self) -> &'static str {
        match self {
            Kind::Detector => "TRANSCRIBR_DETECTOR",
            Kind::Text => "TRANSCRIBR_TEXT",
            Kind::OcrFind | Kind::OcrRead => "TRANSCRIBR_OCR",
        }
    }
}

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// Download the models the .toml files there name, check their hashes, and put them in crates/transcribr-app/models/ (does nothing
    /// for one that's already there).
    Fetch,
    /// Publish a model as a new GitHub release with only the model and its
    /// checksum, and point its .toml at it. Commit the .toml after.
    Release {
        /// The exported model (`ml/export.py` or `ml/export_text.py`).
        model: PathBuf,
        /// Which model it is.
        #[arg(long, value_enum, default_value = "detector")]
        kind: Kind,
        /// The release's tag, such as `detector-2` or `text-1`.
        #[arg(long)]
        tag: String,
    },
}

/// `detector.toml`: which release of this repository holds the model, or
/// the URL it is at elsewhere, and its SHA-256.
#[derive(Deserialize, Serialize)]
struct Pin {
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    sha256: String,
}

impl Pin {
    /// Where the model is published, for messages.
    fn source(&self) -> String {
        match (&self.release, &self.url) {
            (Some(tag), _) => format!("release {tag}"),
            (None, Some(url)) => url.clone(),
            (None, None) => "nowhere".into(),
        }
    }
}

pub fn run(args: Args) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask has no parent folder")?;
    match args.cmd {
        Cmd::Fetch => fetch_all(root),
        Cmd::Release { model, kind, tag } => release(root, kind, &model, &tag),
    }
}

fn read_pin(root: &Path, kind: Kind) -> Result<Pin> {
    let path = root.join(kind.pin());
    let text = fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))?;
    toml::from_str(&text).with_context(|| format!("reading {path:?}"))
}

pub fn fetch_all(root: &Path) -> Result<()> {
    Kind::ALL.into_iter().try_for_each(|kind| fetch(root, kind))
}

/// Whether the models this commit goes with are there.
pub fn is_fetched(root: &Path) -> Result<bool> {
    for kind in Kind::ALL {
        if !has(root, kind, &read_pin(root, kind)?) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Puts the fetched models in `dir`, in place of any that are there.
pub fn install(root: &Path, dir: &Path) -> Result<()> {
    fetch_all(root)?;
    fs::create_dir_all(dir).with_context(|| format!("creating {dir:?}"))?;
    for kind in Kind::ALL {
        let to = dir.join(kind.file());
        fs::copy(root.join(kind.model()), &to).with_context(|| format!("writing {to:?}"))?;
    }
    println!("installed the models in {}", dir.display());
    Ok(())
}

/// Says so if the user's data folder has other models than the ones this
/// commit goes with: they are used instead of the installed ones.
pub fn warn_of_own(root: &Path) -> Result<()> {
    for kind in Kind::ALL {
        let Some(own) = transcribr_pipeline::user_model_path(&kind.file()) else {
            continue;
        };
        let pin = read_pin(root, kind)?;
        if sha256_hex(&fs::read(&own)?) != pin.sha256 {
            println!(
                "note: {} isn't the model from {}, and is used instead of it. \
                 Remove it to use the installed one.",
                own.display(),
                pin.source()
            );
        }
    }
    Ok(())
}

fn has(root: &Path, kind: Kind, pin: &Pin) -> bool {
    fs::read(root.join(kind.model())).is_ok_and(|bytes| sha256_hex(&bytes) == pin.sha256)
}

fn fetch(root: &Path, kind: Kind) -> Result<()> {
    let pin = read_pin(root, kind)?;
    let (name, file) = (kind.model(), kind.file());
    let model = root.join(&name);
    if has(root, kind, &pin) {
        println!("{name} is already there");
        return Ok(());
    }
    let part = model.with_extension("onnx.part");
    let _ = fs::remove_file(&part);
    let from = match (&pin.release, &pin.url) {
        (Some(tag), _) => {
            download(root, &file, tag, &part)?;
            format!("release {tag}")
        }
        (None, Some(url)) => {
            download_url(url, &part)?;
            url.clone()
        }
        (None, None) => bail!("{} names no release or url", kind.pin()),
    };
    let got = sha256_hex(&fs::read(&part)?);
    if got != pin.sha256 {
        let _ = fs::remove_file(&part);
        bail!(
            "{file} from {from} has hash {got}, but {} expects {}",
            kind.pin(),
            pin.sha256
        );
    }
    fs::rename(&part, &model)?;
    println!("fetched {name} from {from}");
    Ok(())
}

/// Downloads `file` from release `tag` of this repository to `to`: with
/// `gh` if that works (which also reaches a private repository), else from
/// the release's public URL with curl.
fn download(root: &Path, file: &str, tag: &str, to: &Path) -> Result<()> {
    let gh = Command::new("gh")
        .current_dir(root)
        .args(["release", "download", tag, "--pattern", file, "--output"])
        .arg(to)
        .status();
    // It may not be installed, or not logged in.
    if gh.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    let url = format!(
        "https://github.com/{}/releases/download/{tag}/{file}",
        github_repo(root)?
    );
    download_url(&url, to)
}

fn download_url(url: &str, to: &Path) -> Result<()> {
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(to)
        .arg(url)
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

fn release(root: &Path, kind: Kind, model: &Path, tag: &str) -> Result<()> {
    let bytes = fs::read(model).with_context(|| format!("reading {model:?}"))?;
    let sha256 = sha256_hex(&bytes);
    // The assets must be named detector.onnx (or text.onnx) whatever the
    // file is called.
    let file = kind.file();
    let dir = std::env::temp_dir().join(format!("transcribr-{tag}"));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(&file), &bytes)?;
    let checksum = format!("{file}.sha256");
    fs::write(dir.join(&checksum), format!("{sha256}  {file}\n"))?;
    let notes = format!(
        "{} for transcribr, licensed like transcribr \
         itself (AGPL-3.0-or-later; see NOTICE.md).\n\n\
         The app's installers bring it along. To use it with the command-line \
         tool, put `{file}` in transcribr's data folder (on macOS \
         `~/Library/Application Support/transcribr/`, on Windows \
         `%APPDATA%\\transcribr\\`), or point `{}` at it.\n\n\
         SHA-256: `{sha256}`",
        kind.about(),
        kind.variable(),
    );
    let status = Command::new("gh")
        .current_dir(root)
        .args(["release", "create", tag, "--title"])
        .arg(format!("{} ({tag})", kind.title()))
        .args(["--notes", &notes, "--latest=false"])
        .arg(dir.join(&file))
        .arg(dir.join(&checksum))
        .status()
        .context("running gh")?;
    let _ = fs::remove_dir_all(&dir);
    ensure!(status.success(), "gh couldn't create release {tag}");
    write_pin(
        root,
        kind,
        &Pin {
            release: Some(tag.to_string()),
            url: None,
            sha256,
        },
    )?;
    println!("published {tag}; commit {}", kind.pin());
    Ok(())
}

fn write_pin(root: &Path, kind: Kind, pin: &Pin) -> Result<()> {
    let whose = match kind {
        Kind::Detector => "The detector's model",
        Kind::Text => "The text reader's model",
        Kind::OcrFind | Kind::OcrRead => bail!("{} isn't released here", kind.name()),
    };
    let header = format!(
        "# {whose} that goes with this commit: a GitHub release\n\
         # holding only {} and its checksum. `cargo xtask model fetch`\n\
         # downloads it; `cargo xtask model release` publishes a new one.\n",
        kind.file()
    );
    fs::write(
        root.join(kind.pin()),
        format!("{header}{}", toml::to_string(pin)?),
    )?;
    Ok(())
}
