//! `cargo xtask round-trip`: the "never corrupt" gate (PLAN.md §5,
//! "MuseScore smoke test in CI"). Every MusicXML file must come back from
//! MuseScore with what it had.
//!
//! MuseScore's exit code is not trusted: 4.7.5 on macOS has been seen to
//! abort (exit 134) *after* writing its output, even for MusicXML it exported
//! itself. What counts is that it wrote a .mscz, that it could convert that
//! back to MusicXML, and that the measures, notes, rests and ties are as many
//! as before.
//!
//! The same goes for the MuseScore file we write of it ourselves, and there
//! every note must be the same: its pitch, value, voice, ties, slurs, marks.

use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::musescore::{JobEntry, MuseScore};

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

/// One file on its way, with where MuseScore puts what it makes of it.
struct Trip<'a> {
    input: &'a Path,
    /// MuseScore's file of it, and the music back from that.
    theirs: (PathBuf, PathBuf),
    /// The same for the file we write.
    ours: (PathBuf, PathBuf),
}

pub fn run(args: Args) -> Result<()> {
    let musescore = MuseScore::locate(args.musescore.as_deref())?;
    // A new one, so that nothing passes on an earlier output.
    let work = std::env::temp_dir().join(format!("transcribr-round-trip-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let result = run_in(&musescore, &args.files, &work);
    std::fs::remove_dir_all(&work)?;
    result
}

fn run_in(musescore: &MuseScore, files: &[PathBuf], work: &Path) -> Result<()> {
    let trips: Vec<Trip> = files
        .iter()
        .enumerate()
        .map(|(i, input)| {
            let at = |name: &str| work.join(format!("{i}-{name}"));
            Trip {
                input,
                theirs: (at("theirs.mscz"), at("theirs.musicxml")),
                ours: (at("ours.mscz"), at("ours.musicxml")),
            }
        })
        .collect();
    let written: Vec<Result<()>> = trips
        .iter()
        .map(|t| write_ours(t.input, &t.ours.0))
        .collect();
    let there: Vec<(&Path, &Path)> = trips
        .iter()
        .map(|t| (t.input, t.theirs.0.as_path()))
        .collect();
    convert_all(musescore, &there, &work.join("there"))?;
    let back: Vec<(&Path, &Path)> = trips
        .iter()
        .flat_map(|t| [&t.theirs, &t.ours])
        .filter(|(from, _)| from.exists())
        .map(|(from, to)| (from.as_path(), to.as_path()))
        .collect();
    convert_all(musescore, &back, &work.join("back"))?;

    let mut failed = 0;
    for (trip, written) in trips.iter().zip(written) {
        match written.and_then(|()| check(musescore, trip, work)) {
            Ok(counts) => println!("OK: {} ({counts})", trip.input.display()),
            Err(e) => {
                failed += 1;
                eprintln!("FAIL: {}: {e:#}", trip.input.display());
            }
        }
    }
    ensure!(failed == 0, "{failed} of {} files failed", files.len());
    Ok(())
}

/// Converts many files in few starts of MuseScore. What it doesn't get done
/// is left for [`convert`].
fn convert_all(musescore: &MuseScore, jobs: &[(&Path, &Path)], work: &Path) -> Result<()> {
    let entries: Vec<JobEntry> = jobs
        .iter()
        .map(|(from, to)| JobEntry {
            input: from.to_string_lossy().into_owned(),
            out: vec![to.to_string_lossy().into_owned()],
        })
        .collect();
    musescore.run_jobs(&entries, None, 300, 2, work, "round-trip")
}

fn check(musescore: &MuseScore, trip: &Trip, work: &Path) -> Result<String> {
    let before = count(trip.input)?;
    convert(musescore, trip.input, &trip.theirs.0, work)?;
    convert(musescore, &trip.theirs.0, &trip.theirs.1, work)?;
    let after = count(&trip.theirs.1)?;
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
    convert(musescore, &trip.ours.0, &trip.ours.1, work)?;
    let before = bars_in(&std::fs::read_to_string(trip.input)?)?;
    let after = bars_in(&std::fs::read_to_string(&trip.ours.1)?)?;
    ensure!(
        before.len() == after.len(),
        "our own .mscz: {} bars -> {}",
        before.len(),
        after.len()
    );
    for (bar, (before, after)) in before.iter().zip(&after).enumerate() {
        ensure!(
            before == after,
            "our own .mscz: bar {} of all the parts' was {before:#?} and is {after:#?}",
            bar + 1
        );
    }
    Ok(count(trip.input)?
        .map(|(name, n)| format!("{n} {name}"))
        .join(", "))
}

/// Writes the MuseScore file of a score as the app does.
fn write_ours(input: &Path, to: &Path) -> Result<()> {
    let text = std::fs::read_to_string(input)?;
    let written = transcribr_pipeline::mscx::write(&text).map_err(anyhow::Error::msg)?;
    // Else MuseScore would be asked to write it.
    ensure!(
        written.left_out.is_empty(),
        "no place in a MuseScore file for: {}",
        written.left_out.join(", ")
    );
    transcribr_pipeline::merge::save(&text, to, false, None).map_err(anyhow::Error::msg)?;
    Ok(())
}

/// Every bar's chords and rests, part after part, each as text that says all
/// that must be the same.
fn bars_in(text: &str) -> Result<Vec<Vec<String>>> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options)?;
    let mut bars = Vec::new();
    for part in doc.descendants().filter(|n| n.has_tag_name("part")) {
        let mut divisions = 1.0;
        for bar in part.children().filter(|n| n.has_tag_name("measure")) {
            let mut chords: Vec<Chord> = Vec::new();
            for e in bar.children().filter(|n| n.is_element()) {
                let text = |name| {
                    let found = e.descendants().find(|n| n.has_tag_name(name));
                    found.and_then(|n| n.text()).unwrap_or("").trim()
                };
                if let Ok(n) = text("divisions").parse::<f64>() {
                    divisions = n;
                }
                if !e.has_tag_name("note") {
                    continue;
                }
                let has = |name| e.children().any(|n| n.has_tag_name(name));
                if !has("chord") {
                    let duration = text("duration").parse::<f64>().unwrap_or(0.0) / divisions;
                    // A rest for the whole bar has none.
                    let value = if has("rest") { "rest" } else { text("type") };
                    chords.push(Chord {
                        what: format!(
                            "voice {} {duration:.4} {value} {}",
                            text("voice"),
                            text("actual-notes")
                        ),
                        ..Chord::default()
                    });
                }
                let Some(chord) = chords.last_mut() else {
                    bail!("a chord without a first note");
                };
                let mut note = ["step", "alter", "octave", "notehead"].map(text).join(" ");
                let ties = e.children().filter(|n| n.has_tag_name("tie"));
                let ends: BTreeSet<_> = ties.filter_map(|t| t.attribute("type")).collect();
                note += &format!(" ties {ends:?}");
                chord.notes.insert(note);
                chord.marks.extend(marks(e));
            }
            let mut chords: Vec<String> = chords
                .into_iter()
                .map(|c| format!("{} {:?} {:?}", c.what, c.notes, c.marks))
                .collect();
            chords.sort();
            bars.push(chords);
        }
    }
    Ok(bars)
}

/// The notes of a chord in no order, and the marks on any of them: MuseScore
/// moves a mark to another of its notes.
#[derive(Default)]
struct Chord {
    what: String,
    notes: BTreeSet<String>,
    marks: BTreeSet<String>,
}

fn marks(note: roxmltree::Node) -> BTreeSet<String> {
    let all: Vec<_> = note
        .descendants()
        .filter(roxmltree::Node::is_element)
        .collect();
    let is = |name| all.iter().any(|n| n.has_tag_name(name));
    let mut marks = BTreeSet::new();
    for n in &all {
        let name = n.tag_name().name();
        let of = n.parent().map_or("", |p| p.tag_name().name());
        // MuseScore has room for one of these.
        if name == "breath-mark" && is("caesura") {
            continue;
        }
        if ["articulations", "ornaments", "technical"].contains(&of) {
            marks.insert(name.to_string());
        } else if ["slur", "tuplet", "fermata", "slide", "glissando"].contains(&name) {
            let end = n.attribute("type").unwrap_or_default();
            marks.insert(format!("{name} {end}"));
        }
    }
    marks
}

/// Converts one file, unless it has been.
fn convert(musescore: &MuseScore, from: &Path, to: &Path, work: &Path) -> Result<()> {
    let made = || to.metadata().is_ok_and(|m| m.len() > 0);
    if made() {
        return Ok(());
    }
    let log = work.join("alone.log");
    let _ = std::fs::remove_file(&log);
    musescore.export_one(from, to, None, 300, &log)?;
    if !made() {
        let log = std::fs::read(&log).unwrap_or_default();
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

    #[test]
    fn a_mark_belongs_to_the_chord_and_a_tie_to_its_note() {
        let bar = |first: &str, second: &str| {
            let text = format!(
                "<score-partwise><part><measure><attributes><divisions>2</divisions></attributes>\
                 <note><pitch><step>C</step><octave>5</octave></pitch><duration>2</duration>{first}</note>\
                 <note><chord/><pitch><step>E</step><octave>5</octave></pitch><duration>2</duration>{second}</note>\
                 </measure></part></score-partwise>"
            );
            bars_in(&text).unwrap()
        };
        let accent = "<notations><articulations><accent/></articulations></notations>";
        assert_eq!(bar(accent, ""), bar("", accent));
        assert_ne!(bar(accent, ""), bar("", ""));
        let tie = "<tie type=\"start\"/>";
        assert_ne!(bar(tie, ""), bar("", tie));
    }
}
