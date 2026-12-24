//! Finding and starting MuseScore: `MSCORE_BIN`, else `mscore` on the
//! `PATH`, else where the installer puts MuseScore 4.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::RwLock;

/// Where MuseScore 4's installers put the binary.
const INSTALLED: &[&str] = &[
    "/Applications/MuseScore 4.app/Contents/MacOS/mscore",
    "C:\\Program Files\\MuseScore 4\\bin\\MuseScore4.exe",
    "/usr/bin/mscore4portable",
];

/// Where a person says it is, before anywhere else.
static CHOSEN: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Takes the MuseScore at `path`, its program or on macOS its app, rather
/// than one that is looked for.
pub fn choose(path: Option<PathBuf>) {
    if let Ok(mut chosen) = CHOSEN.write() {
        *chosen = path.map(program);
    }
}

/// Whether [`choose`] would find a program at `path`.
pub fn is_there(path: &Path) -> bool {
    is_file(&program(path.to_path_buf()))
}

/// The program in a macOS app; any other path as it is.
fn program(path: PathBuf) -> PathBuf {
    let inside = path.join("Contents/MacOS/mscore");
    if is_file(&inside) {
        inside
    } else {
        path
    }
}

pub fn find() -> Option<PathBuf> {
    let chosen = CHOSEN.read().ok().and_then(|c| c.clone());
    find_in(
        chosen
            .filter(|b| is_file(b))
            .or_else(|| std::env::var_os("MSCORE_BIN").map(PathBuf::from)),
        std::env::var_os("PATH"),
    )
}

fn find_in(configured: Option<PathBuf>, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(bin) = configured.filter(|b| is_file(b)) {
        return Some(bin);
    }
    let exe = format!("mscore{}", std::env::consts::EXE_SUFFIX);
    path.iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(&exe))
        .chain(INSTALLED.iter().map(PathBuf::from))
        .find(|p| is_file(p))
}

fn is_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file())
}

fn find_or_say() -> Result<PathBuf, String> {
    find().ok_or_else(|| {
        "MuseScore 4 isn't installed where transcribr looks for it. \
         Install it from musescore.org, or say where it is in the app's settings \
         or in MSCORE_BIN."
            .to_string()
    })
}

/// Converts files with one run of MuseScore: each pair is a file and
/// what to make of it, by its extension. `scratch` is a folder for the
/// list of jobs. MuseScore sometimes aborts after writing its output, so
/// what counts is the files, not the exit code.
pub fn convert(jobs: &[(PathBuf, PathBuf)], scratch: &Path) -> Result<(), String> {
    convert_styled(jobs, None, scratch)
}

/// [`convert`], with scores given the style in the file `style`, if any.
pub fn convert_styled(
    jobs: &[(PathBuf, PathBuf)],
    style: Option<&Path>,
    scratch: &Path,
) -> Result<(), String> {
    if jobs.is_empty() {
        return Ok(());
    }
    let bin = find_or_say()?;
    let list: Vec<_> = jobs
        .iter()
        .map(|(from, to)| serde_json::json!({ "in": from, "out": to }))
        .collect();
    let path = scratch.join("jobs.json");
    std::fs::write(&path, serde_json::Value::from(list).to_string())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let output = Command::new(&bin)
        .args(style.iter().flat_map(|s| ["-S".as_ref(), s.as_os_str()]))
        .arg("-j")
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("couldn't start MuseScore ({}): {e}", bin.display()))?;
    for (from, to) in jobs {
        if !to.metadata().is_ok_and(|m| m.len() > 0) {
            return Err(format!(
                "MuseScore couldn't convert {}: {}",
                from.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    Ok(())
}

/// Opens `score` in MuseScore without waiting for it.
pub fn open(score: &Path) -> Result<(), String> {
    let bin = find_or_say()?;
    Command::new(&bin)
        .arg(score)
        .spawn()
        .map(drop)
        .map_err(|e| format!("couldn't start MuseScore ({}): {e}", bin.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mscore_bin_comes_first_then_the_path() {
        let dir = std::env::temp_dir().join(format!("transcribr-mscore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let on_path = dir.join(format!("mscore{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&on_path, "").unwrap();
        let configured = dir.join("my-mscore");
        std::fs::write(&configured, "").unwrap();

        let path = Some(dir.clone().into_os_string());
        assert_eq!(
            find_in(Some(configured.clone()), path.clone()),
            Some(configured)
        );
        assert_eq!(
            find_in(Some(dir.join("missing")), path),
            Some(on_path.clone())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
