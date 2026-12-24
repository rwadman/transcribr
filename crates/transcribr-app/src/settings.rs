//! What a person has set for the app, kept in a file between runs and
//! shared by all its windows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many pieces last worked on are kept.
const RECENT: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// As the system is.
    #[default]
    System,
    Light,
    Dark,
}

/// The kind of file to offer first when a score is saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveAs {
    #[default]
    Musescore,
    Musicxml,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub save_as: SaveAs,
    /// The MuseScore file whose look scores get.
    pub template: Option<PathBuf>,
    /// Where MuseScore is, if not where it is looked for.
    pub musescore: Option<PathBuf>,
    /// The keys that aren't the usual ones, by what they do. The window
    /// knows which there are.
    pub keys: BTreeMap<String, String>,
    /// Saved work last opened or saved, newest first.
    pub recent: Vec<PathBuf>,
}

impl Settings {
    /// Those in the file at `path`, or the usual ones. A file that can't be
    /// made sense of is put aside rather than written over.
    pub fn load(path: &Path) -> Settings {
        let Ok(json) = std::fs::read(path) else {
            return Settings::default();
        };
        serde_json::from_slice(&json).unwrap_or_else(|e| {
            eprintln!("{} can't be read: {e}", path.display());
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Settings::default()
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let failed = |e: String| format!("couldn't save the settings: {e}");
        let json = serde_json::to_vec_pretty(self).map_err(|e| failed(e.to_string()))?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| failed(e.to_string()))?;
        }
        let part = path.with_extension("json.part");
        std::fs::write(&part, json)
            .and_then(|()| std::fs::rename(&part, path))
            .map_err(|e| failed(e.to_string()))
    }

    /// Puts `work` first among the pieces last worked on.
    pub fn worked_on(&mut self, work: &Path) {
        self.recent.retain(|r| r != work);
        self.recent.insert(0, work.to_path_buf());
        self.recent.truncate(RECENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept_and_damaged_ones_put_aside() {
        let dir = std::env::temp_dir().join(format!("transcribr-settings-{}", std::process::id()));
        let path = dir.join("a/settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let mut settings = Settings {
            appearance: Appearance::Dark,
            template: Some("/x/Big band.mscz".into()),
            ..Settings::default()
        };
        settings.keys.insert("save".into(), "Mod+D".into());
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        // Of a version with fewer of them.
        std::fs::write(&path, r#"{"appearance": "light"}"#).unwrap();
        assert_eq!(Settings::load(&path).appearance, Appearance::Light);

        std::fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        assert!(path.with_extension("json.bad").is_file() && !path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_piece_last_worked_on_comes_first() {
        let mut settings = Settings::default();
        for i in 0..10 {
            settings.worked_on(Path::new(&format!("/{i}")));
        }
        settings.worked_on(Path::new("/5"));
        assert_eq!(settings.recent.len(), RECENT);
        assert_eq!(settings.recent[..2], [PathBuf::from("/5"), "/9".into()]);
        assert_eq!(
            settings.recent.iter().filter(|r| r.ends_with("5")).count(),
            1
        );
    }
}
