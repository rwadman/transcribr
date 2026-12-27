//! Copies of unsaved work, to go on with after a crash. Each run of the app
//! has a folder of its own for them, with a file it keeps locked: the
//! copies in a folder nobody has locked are those of a run that ended
//! without saving or discarding them.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::project::Project;
use crate::work;

const LOCK: &str = "lock";

/// This run's copies.
pub struct Store {
    dir: PathBuf,
    /// Locked for as long as the app runs, however it ends.
    _lock: File,
}

/// What is said beside a copy about the work in it.
#[derive(Default, Serialize, Deserialize)]
struct About {
    title: String,
    /// The file it was last saved to or opened from.
    file: Option<PathBuf>,
}

/// Work that can be gone on with.
#[derive(Debug, PartialEq, Serialize)]
pub struct Found {
    /// Its folder and name, for [`take`] and [`discard`].
    pub id: String,
    pub title: String,
    pub file: Option<PathBuf>,
    /// When it was copied last, in milliseconds as JavaScript counts them.
    pub time: u64,
}

fn millis(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as u64
}

fn about(copy: &Path) -> PathBuf {
    copy.with_extension("json")
}

impl Store {
    /// A new folder in `root` for the copies of this run.
    pub fn new(root: &Path) -> Result<Store, String> {
        let name = format!("{}-{}", std::process::id(), millis(SystemTime::now()));
        let dir = root.join(name);
        let made = fs::create_dir_all(&dir)
            .and_then(|()| File::create(dir.join(LOCK)))
            .map_err(|e| e.to_string())?;
        made.try_lock().map_err(|e| e.to_string())?;
        Ok(Store { dir, _lock: made })
    }

    /// Where the copy of the work in the window called `label` is.
    fn copy(&self, label: &str) -> PathBuf {
        self.dir.join(label).with_extension(work::EXTENSION)
    }

    /// Copies `project`, over the window's last copy.
    pub fn keep(
        &self,
        label: &str,
        project: &Project,
        file: Option<PathBuf>,
    ) -> Result<(), String> {
        let title = project.title();
        let json = serde_json::to_vec(&About { title, file }).map_err(|e| e.to_string())?;
        let copy = self.copy(label);
        work::save(project, &copy)?;
        fs::write(about(&copy), json).map_err(|e| e.to_string())
    }

    /// The window's work is saved, or isn't wanted.
    pub fn forget(&self, label: &str) {
        remove(&self.copy(label));
    }

    /// Makes the copy found as `id` the one of the window called `label`.
    pub fn take(&self, root: &Path, id: &str, label: &str) -> Result<PathBuf, String> {
        let copy = path_of(root, id)?;
        let own = self.copy(label);
        fs::rename(&copy, &own).map_err(|e| e.to_string())?;
        let _ = fs::rename(about(&copy), about(&own));
        Ok(own)
    }
}

fn remove(copy: &Path) {
    let _ = fs::remove_file(copy);
    let _ = fs::remove_file(about(copy));
}

/// The copies in `root` of runs that have ended, newest first. Folders of
/// those that left none are removed.
pub fn found(root: &Path) -> Vec<Found> {
    let dirs = fs::read_dir(root).into_iter().flatten().flatten();
    let mut all = Vec::new();
    for dir in dirs.map(|d| d.path()).filter(|d| d.is_dir()) {
        let lock = File::open(dir.join(LOCK));
        if lock.as_ref().is_ok_and(|l| l.try_lock().is_err()) {
            continue;
        }
        let copies = in_folder(&dir);
        if copies.is_empty() {
            let _ = fs::remove_file(dir.join(LOCK));
            // Not if there's anything else in it.
            let _ = fs::remove_dir(&dir);
        }
        all.extend(copies);
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.time));
    all
}

fn in_folder(dir: &Path) -> Vec<Found> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == work::EXTENSION))
        .filter_map(|copy| {
            let name = |p: &Path| Some(p.file_name()?.to_str()?.to_string());
            let said = fs::read(about(&copy)).ok();
            let said = said.and_then(|json| serde_json::from_slice(&json).ok());
            let About { title, file } = said.unwrap_or_default();
            Some(Found {
                id: format!("{}/{}", name(dir)?, name(&copy)?),
                title: if title.is_empty() {
                    "score".into()
                } else {
                    title
                },
                file,
                time: millis(fs::metadata(&copy).and_then(|m| m.modified()).ok()?),
            })
        })
        .collect()
}

/// The copy found as `id`: one of those there are, and nothing else.
fn path_of(root: &Path, id: &str) -> Result<PathBuf, String> {
    let known = found(root).iter().any(|f| f.id == id);
    known
        .then(|| root.join(id))
        .ok_or_else(|| "it isn't there any more".to_string())
}

/// Deletes a copy that isn't wanted.
pub fn discard(root: &Path, id: &str) -> Result<(), String> {
    remove(&path_of(root, id)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{tests::blank_page, Doc};

    fn root(name: &str) -> PathBuf {
        let name = format!("transcribr-recovery-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&root);
        root
    }

    fn project() -> Project {
        let doc = Doc::new(vec!["/x/Song.pdf".into()], &[blank_page()]);
        Project::new(vec![doc], 0)
    }

    #[test]
    fn work_of_a_run_that_ended_is_found_and_taken_over() {
        let root = root("taken");
        let crashed = Store::new(&root).unwrap();
        let file = Some(PathBuf::from("/x/Song.transcribr"));
        crashed.keep("main", &project(), file.clone()).unwrap();
        crashed.keep("work-1", &project(), None).unwrap();
        crashed.forget("work-1");
        // It is in use as long as the run goes on.
        assert_eq!(found(&root), []);
        drop(crashed);
        let [copy] = &found(&root)[..] else {
            panic!("one copy")
        };
        assert_eq!((copy.title.as_str(), &copy.file), ("Song", &file));

        std::thread::sleep(std::time::Duration::from_millis(2));
        let next = Store::new(&root).unwrap();
        let own = next.take(&root, &copy.id, "main").unwrap();
        assert_eq!(work::load(&own).unwrap().title(), "Song");
        assert!(next.take(&root, &copy.id, "main").is_err());
        assert_eq!(found(&root), []);
        drop(next);
        // Taken over but not saved: still there after another crash.
        let again = found(&root);
        assert_eq!((again.len(), &again[0].file), (1, &file));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_copies_can_be_discarded() {
        let root = root("discarded");
        drop(Store::new(&root).map(|s| s.keep("main", &project(), None)));
        fs::write(root.join("else.transcribr"), "").unwrap();
        assert!(discard(&root, "else.transcribr").is_err());
        assert!(discard(&root, "../x").is_err());
        let id = found(&root)[0].id.clone();
        discard(&root, &id).unwrap();
        assert_eq!(found(&root), []);
        // Its folder went too.
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
