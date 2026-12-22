//! `cargo xtask round-trip`: the "never corrupt" gate (PLAN.md §5,
//! "MuseScore smoke test in CI"). Every MusicXML file must come back from
//! MuseScore with what it had.
//!
//! MuseScore's exit code is not trusted: 4.7.5 on macOS has been seen to
//! abort (exit 134) *after* writing its output, even for MusicXML it exported
//! itself. What counts is that it wrote a .mscz, that it could convert that
//! back to MusicXML, and that the measures, notes, rests and ties are as many
//! as before.

use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};

use crate::musescore::MuseScore;

#[derive(clap::Args)]
pub struct Args {
    /// MusicXML files.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// MuseScore's program file [default: $MSCORE_BIN, `mscore` on the PATH,
    /// or where MuseScore 4 is usually installed]
    #[arg(long)]
    musescore: Option<String>,
}

pub fn run(args: Args) -> Result<()> {
    let musescore = MuseScore::locate(args.musescore.as_deref())?;
    let work = std::env::temp_dir().join(format!("transcribr-round-trip-{}", std::process::id()));
    let mut failed = 0;
    for file in &args.files {
        std::fs::create_dir_all(&work)?;
        match round_trip(&musescore, file, &work) {
            Ok(counts) => println!("OK: {} ({counts})", file.display()),
            Err(e) => {
                failed += 1;
                eprintln!("FAIL: {}: {e:#}", file.display());
            }
        }
        // Emptied for the next file, which must not pass on this one's output.
        std::fs::remove_dir_all(&work)?;
    }
    ensure!(failed == 0, "{failed} of {} files failed", args.files.len());
    Ok(())
}

fn round_trip(musescore: &MuseScore, input: &Path, work: &Path) -> Result<String> {
    let before = count(input)?;
    let (mscz, back) = (work.join("out.mscz"), work.join("back.musicxml"));
    convert(musescore, input, &mscz, &work.join("export.log"))?;
    convert(musescore, &mscz, &back, &work.join("reimport.log"))?;
    let after = count(&back)?;
    let changed: Vec<String> = before
        .iter()
        .zip(&after)
        .filter(|(b, a)| b != a)
        .map(|((name, b), (_, a))| format!("{name} {b} -> {a}"))
        .collect();
    ensure!(
        changed.is_empty(),
        "changed across the round trip: {}",
        changed.join(", ")
    );
    Ok(before.map(|(name, n)| format!("{n} {name}")).join(", "))
}

fn convert(musescore: &MuseScore, from: &Path, to: &Path, log: &Path) -> Result<()> {
    musescore.export_one(from, to, None, 300, log)?;
    if !to.metadata().is_ok_and(|m| m.len() > 0) {
        let log = std::fs::read(log).unwrap_or_default();
        bail!(
            "MuseScore did not produce {}\n{}",
            to.file_name().unwrap_or_default().to_string_lossy(),
            String::from_utf8_lossy(&log).trim()
        );
    }
    Ok(())
}

/// How many there are of what must survive.
fn count(path: &Path) -> Result<[(&'static str, usize); 4]> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    count_in(&text).with_context(|| format!("parsing {}", path.display()))
}

fn count_in(text: &str) -> Result<[(&'static str, usize); 4]> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options)?;
    let elements = |name| doc.descendants().filter(move |n| n.has_tag_name(name));
    Ok([
        ("measures", elements("measure").count()),
        ("notes", elements("note").count()),
        ("rests", elements("rest").count()),
        (
            "ties",
            elements("tie")
                .filter(|t| t.attribute("type") == Some("start"))
                .count(),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_elements_with_and_without_attributes() {
        let xml = r#"<!DOCTYPE score-partwise PUBLIC "-//Recordare//DTD MusicXML 4.0 Partwise//EN" "http://www.musicxml.org/dtds/partwise.dtd">
            <score-partwise><part><measure number="1">
              <note default-x="10"><tie type="start"/><notations/></note>
              <note><tie type="stop"/></note>
              <note><rest measure="yes"/></note>
            </measure></part></score-partwise>"#;
        assert_eq!(
            count_in(xml).unwrap(),
            [("measures", 1), ("notes", 3), ("rests", 1), ("ties", 1)]
        );
    }
}
