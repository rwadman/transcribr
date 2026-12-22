//! `cargo xtask xsd`: validates MusicXML files against the official MusicXML
//! 4.0 XSD (PLAN.md §2, layer 4). Our own checker verifies durations and
//! ties; this catches what it doesn't look at: element order, unknown
//! elements, out-of-range values.
//!
//! The schema is downloaded once from the W3C repository (pinned to the v4.0
//! tag, checked against known hashes) into target/musicxml-xsd/. Validating
//! takes `xmllint`, from libxml2.

use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{self, sha256_hex};

const BASE: &str = "https://raw.githubusercontent.com/w3c/musicxml/v4.0/schema";
/// The schema and those it imports, with their SHA-256.
const SCHEMAS: &[(&str, &str)] = &[
    (
        "musicxml.xsd",
        "bfe37ed25a9ec00e6f2591d53df260b84efe12aed209ba3ac0a76f9287665a99",
    ),
    (
        "xml.xsd",
        "616a3077df5cfc954ac74a75abe9697b95eef7a85dbe09367d995a483e840eb5",
    ),
    (
        "xlink.xsd",
        "6e601f8eeb41618b50e4c7f944dff754e57ea43b602755470dda24c9c2f6df92",
    ),
];

#[derive(clap::Args)]
pub struct Args {
    /// MusicXML files.
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

pub fn run(args: Args) -> Result<()> {
    let dir = util::target_dir().join("musicxml-xsd");
    fs::create_dir_all(&dir)?;
    for (name, sha256) in SCHEMAS {
        fetch(&dir, name, sha256)?;
    }
    // The schema imports the other two by URL; point it at the local copies.
    let schema = dir.join("musicxml-local.xsd");
    let text = fs::read_to_string(dir.join("musicxml.xsd"))?.replace(
        "schemaLocation=\"http://www.musicxml.org/xsd/",
        "schemaLocation=\"",
    );
    fs::write(&schema, text)?;

    let out = Command::new("xmllint")
        .args(["--noout", "--nonet", "--schema"])
        .arg(&schema)
        .args(&args.files)
        .output()
        .context("running xmllint, which comes with libxml2")?;
    if !out.status.success() {
        for line in String::from_utf8_lossy(&out.stderr).lines() {
            if !line.ends_with(" validates") {
                eprintln!("{line}");
            }
        }
        bail!("XSD validation failed (see above)");
    }
    println!(
        "OK: {} file(s) valid against the MusicXML 4.0 XSD",
        args.files.len()
    );
    Ok(())
}

fn fetch(dir: &Path, name: &str, sha256: &str) -> Result<()> {
    let path = dir.join(name);
    if fs::read(&path).is_ok_and(|bytes| sha256_hex(&bytes) == sha256) {
        return Ok(());
    }
    let url = format!("{BASE}/{name}");
    let part = dir.join(format!("{name}.part"));
    let status = Command::new("curl")
        .args(["-sSfL", "--retry", "3", "-o"])
        .arg(&part)
        .arg(&url)
        .status()
        .context("running curl")?;
    ensure!(status.success(), "couldn't download {url}");
    if sha256_hex(&fs::read(&part)?) != sha256 {
        let _ = fs::remove_file(&part);
        bail!("{url} doesn't have the expected hash");
    }
    fs::rename(&part, &path)?;
    Ok(())
}
