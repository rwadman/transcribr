//! Merging score files into one: reading each kind of file, merging them
//! ([`transcribr_musicxml::merge`]) and writing the kind asked for.
//! We write MuseScore files ourselves; to read them, MuseScore must be
//! installed.

use std::path::{Path, PathBuf};

use transcribr_musicxml::{Assembled, Assembly, MergeInput};

use crate::mscx;
use crate::mscz::{self, Finish, Template};
use crate::musescore;

/// File types that can be merged.
pub const INPUT_TYPES: &[&str] = &["mscz", "mscx", "musicxml", "xml", "mxl"];

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_musescore(path: &Path) -> bool {
    matches!(extension(path).as_str(), "mscz" | "mscx")
}

/// An error if `output` is one of the files to merge: it would be lost,
/// and with `*.mscz` as inputs it is likely the score merged last time.
pub fn check_output(inputs: &[PathBuf], output: &Path) -> Result<(), String> {
    let Ok(there) = output.canonicalize() else {
        return Ok(());
    };
    match inputs
        .iter()
        .find(|i| i.canonicalize().is_ok_and(|i| i == there))
    {
        Some(input) => Err(format!(
            "{} is both a file to merge and the output; choose another output",
            input.display()
        )),
        None => Ok(()),
    }
}

/// Makes scores of the parts in `inputs`, in the order given: one unless
/// `how` says otherwise.
pub fn merge(inputs: &[PathBuf], how: Assembly) -> Result<Assembled, String> {
    if let Some(other) = inputs
        .iter()
        .find(|i| !INPUT_TYPES.contains(&extension(i).as_str()))
    {
        return Err(format!(
            "{}: can't merge this kind of file (only {})",
            other.display(),
            INPUT_TYPES.join(", ")
        ));
    }
    let scratch = Scratch::new()?;
    // MuseScore takes seconds to start: convert all its files in one go.
    let mut readable = Vec::new();
    let mut jobs = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        if is_musescore(input) {
            if !input.is_file() {
                return Err(format!("{}: no such file", input.display()));
            }
            let converted = scratch.0.join(format!("{index}.musicxml"));
            jobs.push((input.clone(), converted.clone()));
            readable.push(converted);
        } else {
            readable.push(input.clone());
        }
    }
    musescore::convert(&jobs, &scratch.0)?;

    let mut scores = Vec::new();
    for (input, readable) in inputs.iter().zip(&readable) {
        let failed = |e: String| format!("{}: {e}", input.display());
        let mut bytes = std::fs::read(readable).map_err(|e| failed(e.to_string()))?;
        if extension(readable) == "mxl" {
            bytes = transcribr_musicxml::read_mxl(&bytes).map_err(|e| failed(e.to_string()))?;
        }
        scores.push(MergeInput {
            name: input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            musicxml: text(&bytes).ok_or_else(|| failed("unknown text encoding".into()))?,
        });
    }
    transcribr_musicxml::assemble(&scores, how).map_err(|e| e.to_string())
}

/// Where each of several scores goes, if `output` is where they are to be:
/// `names` are those of each one's parts. The first has that name itself
/// unless there is one for `each` part.
pub fn outputs(output: &Path, names: &[Vec<String>], each: bool) -> Vec<PathBuf> {
    let stem = output.file_stem().map(|s| s.to_string_lossy());
    let stem = stem.unwrap_or_default();
    let mut paths: Vec<PathBuf> = Vec::new();
    for (index, parts) in names.iter().enumerate() {
        if names.len() == 1 || (index == 0 && !each) {
            paths.push(output.to_path_buf());
            continue;
        }
        let own = match parts.as_slice() {
            [first, second, _, ..] => {
                format!("{first}, {second} and {} more", parts.len() - 2)
            }
            few => few.join(", "),
        };
        // No name of a file has these in it.
        let own: String = own
            .chars()
            .map(|c| {
                let bad = c.is_control() || "/\\:*?\"<>|".contains(c);
                if bad {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let named = |number: usize| {
            let number = if number > 1 {
                format!(" {number}")
            } else {
                String::new()
            };
            let mut name = format!("{stem} - {}{number}", own.trim());
            if let Some(extension) = output.extension() {
                name.push('.');
                name.push_str(&extension.to_string_lossy());
            }
            output.with_file_name(name)
        };
        // Some systems take "a" and "A" for the same.
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let free = (1..)
            .map(named)
            .find(|p| paths.iter().all(|other| lower(other) != lower(p)));
        paths.extend(free);
    }
    paths
}

/// Writes merged MusicXML to `output`: as a MuseScore file, compressed
/// or plain, by its extension (or compressed if `mxl` is set). A MuseScore
/// file gets the look of `template`. Returns what of the score couldn't go in
/// a MuseScore file, which is nothing unless it comes from another program.
pub fn save(
    musicxml: &str,
    output: &Path,
    mxl: bool,
    template: Option<&Template>,
) -> Result<Vec<String>, String> {
    let failed = |e: String| format!("{}: {e}", output.display());
    if is_musescore(output) {
        let score = mscx::write(musicxml).map_err(failed)?;
        // MuseScore, if it is there, has a place for all it reads.
        if !score.left_out.is_empty() && musescore::find().is_some() {
            convert(musicxml, output, template)?;
            return Ok(Vec::new());
        }
        let credits = transcribr_musicxml::credits(musicxml).map_err(failed)?;
        let bytes = if extension(output) == "mscz" {
            let name = output.file_stem().map(|s| s.to_string_lossy());
            let name = name.as_deref().unwrap_or("score");
            mscz::pack(&score, name, &credits, template).map_err(failed)?
        } else {
            let text = mscz::pack_plain(&score, &credits, template).map_err(failed)?;
            text.into_bytes()
        };
        std::fs::write(output, bytes).map_err(|e| failed(e.to_string()))?;
        return Ok(score.left_out);
    }
    let bytes = if mxl || crate::is_mxl(output) {
        transcribr_musicxml::write_mxl(musicxml).map_err(|e| failed(e.to_string()))?
    } else {
        musicxml.as_bytes().to_vec()
    };
    std::fs::write(output, bytes).map_err(|e| failed(e.to_string()))?;
    Ok(Vec::new())
}

/// Has MuseScore make a MuseScore file of a score from another program, with
/// things in it that [`mscx`] has no place for.
fn convert(musicxml: &str, output: &Path, template: Option<&Template>) -> Result<(), String> {
    let failed = |e: String| format!("{}: {e}", output.display());
    let scratch = Scratch::new()?;
    let plain = scratch.0.join("merged.musicxml");
    let made = scratch.0.join(format!("merged-out.{}", extension(output)));
    std::fs::write(&plain, musicxml).map_err(|e| failed(e.to_string()))?;
    let style = match template.and_then(|t| t.style.as_deref()) {
        Some(style) => {
            let path = scratch.0.join("template.mss");
            std::fs::write(&path, style).map_err(|e| failed(e.to_string()))?;
            Some(path)
        }
        None => None,
    };
    musescore::convert_styled(&[(plain, made.clone())], style.as_deref(), &scratch.0)?;
    let with = Finish {
        credits: &transcribr_musicxml::credits(musicxml).map_err(failed)?,
        wavy_glissandos: &transcribr_musicxml::wavy_glissandos(musicxml).map_err(failed)?,
        signs: &transcribr_musicxml::signs(musicxml).map_err(failed)?,
        template,
    };
    let bytes = std::fs::read(&made).map_err(|e| failed(e.to_string()))?;
    let finished = if extension(output) == "mscz" {
        mscz::finish(&bytes, &with).map_err(failed)?
    } else {
        let score = String::from_utf8(bytes).map_err(|e| failed(e.to_string()))?;
        let score = mscz::finish_score(&score, &with).map_err(failed)?;
        score.into_bytes()
    };
    std::fs::write(&made, finished).map_err(|e| failed(e.to_string()))?;
    // Only a finished file replaces one that's there.
    std::fs::copy(&made, output).map_err(|e| failed(e.to_string()))?;
    Ok(())
}

/// UTF-8, or UTF-16 with a byte order mark, as some programs export.
fn text(bytes: &[u8]) -> Option<String> {
    let utf16 = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks()
            .0
            .iter()
            .map(|&unit| pair(unit))
            .collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

/// A temporary folder, removed when done with.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "transcribr-merge-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_musicxml::{MergeError, Merged};

    /// Into one score, as they are.
    fn merge(inputs: &[PathBuf]) -> Result<Merged, String> {
        let mut made = super::merge(inputs, Assembly::default())?;
        made.scores.pop().ok_or(MergeError::Nothing.to_string())
    }

    #[test]
    fn several_scores_are_named_after_their_parts() {
        let names = |names: &[&[&str]]| -> Vec<Vec<String>> {
            let own = |n: &&[&str]| n.iter().map(|s| s.to_string()).collect();
            names.iter().map(own).collect()
        };
        let named = |n: &[&[&str]], each| -> Vec<String> {
            let paths = outputs(Path::new("/x/Song.mscz"), &names(n), each);
            let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
            paths.iter().map(name).collect()
        };
        assert_eq!(named(&[&["Flute"]], true), ["Song.mscz"]);
        assert_eq!(
            named(
                &[&["Flute", "Oboe"], &["Bass/Tuba"], &["A", "B", "C"]],
                false
            ),
            [
                "Song.mscz",
                "Song - Bass-Tuba.mscz",
                "Song - A, B and 1 more.mscz"
            ]
        );
        assert_eq!(
            named(&[&["Horn"], &["horn"]], true),
            ["Song - Horn.mscz", "Song - horn 2.mscz"]
        );
    }

    fn write_part(path: &Path, name: &str) {
        let score = transcribr_ir::skeleton(
            &[name.to_string()],
            4,
            transcribr_ir::Key::c_major(),
            transcribr_ir::Time::common(),
        )
        .unwrap();
        std::fs::write(path, crate::write(&score, crate::is_mxl(path)).bytes).unwrap();
    }

    #[test]
    fn plain_and_compressed_files_merge() {
        let dir = Scratch::new().unwrap();
        let (flute, bass) = (dir.0.join("a.mxl"), dir.0.join("b.musicxml"));
        write_part(&flute, "Flute");
        write_part(&bass, "Bass");
        let merged = merge(&[flute, bass]).unwrap();
        assert_eq!(merged.parts, ["Flute", "Bass"]);
        let out = dir.0.join("out.mxl");
        save(&merged.musicxml, &out, false, None).unwrap();
        assert_eq!(merge(&[out]).unwrap().parts, ["Flute", "Bass"]);
    }

    #[test]
    fn a_musescore_file_is_written_without_musescore() {
        let dir = Scratch::new().unwrap();
        let flute = dir.0.join("a.musicxml");
        write_part(&flute, "Flute");
        let merged = merge(&[flute]).unwrap();
        for name in ["out.mscz", "out.mscx"] {
            let out = dir.0.join(name);
            let left_out = save(&merged.musicxml, &out, false, None).unwrap();
            assert!(left_out.is_empty(), "{left_out:?}");
            // It reads as one.
            Template::read(&out).unwrap();
        }
    }

    #[test]
    fn an_input_is_not_overwritten() {
        let dir = Scratch::new().unwrap();
        let (bass, new) = (dir.0.join("b.musicxml"), dir.0.join("new.musicxml"));
        write_part(&bass, "Bass");
        assert!(check_output(std::slice::from_ref(&bass), &dir.0.join("./b.musicxml")).is_err());
        assert!(check_output(&[bass], &new).is_ok());
    }

    #[test]
    fn other_files_are_refused() {
        let error = merge(&[PathBuf::from("part.pdf")]).unwrap_err();
        assert!(error.contains("part.pdf"), "{error}");
        assert!(merge(&[PathBuf::from("missing.mscz")])
            .unwrap_err()
            .contains("no such file"));
    }

    #[test]
    fn utf16_text_is_read() {
        let bytes: Vec<u8> = [0xFFu8, 0xFE]
            .into_iter()
            .chain("<a/>".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(text(&bytes).as_deref(), Some("<a/>"));
    }
}
