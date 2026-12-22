use anyhow::Result;
use sha2::{Digest, Sha256};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Stable 64-bit seed from a string (for splits and deterministic degradation).
pub fn seed_of(s: &str) -> u64 {
    let h = Sha256::digest(s.as_bytes());
    u64::from_le_bytes(h[..8].try_into().unwrap())
}

fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'å' | 'ä' | 'à' | 'á' | 'â' | 'ã' => "a",
        'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => "o",
        'é' | 'è' | 'ê' | 'ë' => "e",
        'ü' | 'ù' | 'ú' | 'û' => "u",
        'í' | 'ì' | 'î' | 'ï' => "i",
        'ç' => "c",
        'ñ' => "n",
        'ß' => "ss",
        '♭' => "b",
        '♯' => "sharp",
        '\'' | '’' => "",
        _ => return None,
    })
}

/// Lowercase ASCII words: "Trumpet in B♭" -> "trumpet in bb", "Ain't" -> "aint".
fn ascii_words(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if let Some(f) = fold(c) {
            out.push_str(f);
        } else {
            out.push(' ');
        }
    }
    out
}

/// File/directory-safe name: "Trumpet in B♭" -> "trumpet-in-bb".
pub fn slugify(s: &str) -> String {
    let slug = ascii_words(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "untitled".into()
    } else {
        slug
    }
}

/// Key for matching titles and part names: "Trumpet_in_Bb" and "Trumpet in B♭" both give "trumpetinbb".
pub fn norm(s: &str) -> String {
    ascii_words(s).split_whitespace().collect()
}

/// The repository's root.
pub fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is in the repository")
}

/// Where Cargo builds, for both workspaces.
pub fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace().join("target"))
}

pub fn expand_tilde(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

/// Online-only placeholder (e.g. a Google Drive file that hasn't been downloaded).
/// Reading one asks the cloud provider to fetch it, which hangs when the provider isn't running.
#[cfg(target_os = "macos")]
pub fn is_dataless(meta: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
pub fn is_dataless(_meta: &Metadata) -> bool {
    false
}

/// Read a file, retrying a couple of times on timeouts from cloud-synced folders.
pub fn read_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut last = None;
    for attempt in 0..3 {
        match std::fs::read(path) {
            Ok(b) => return Ok(b),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                last = Some(e);
                std::thread::sleep(Duration::from_secs(1 + attempt));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap())
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

/// Numbered page files MuseScore writes for `<stem>.<ext>`: `<stem>-1.<ext>`, `<stem>-2.<ext>`, …
pub fn page_files(dir: &Path, stem: &str, ext: &str) -> Vec<(usize, PathBuf)> {
    let mut pages: Vec<(usize, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n = name
                .strip_prefix(&format!("{stem}-"))?
                .strip_suffix(&format!(".{ext}"))?;
            Some((n.parse().ok()?, e.path()))
        })
        .collect();
    pages.sort();
    pages
}

pub fn dir_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// SplitMix64: small, stable across versions, good enough for picking degradation parameters.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    pub fn gauss(&mut self) -> f64 {
        let u1 = self.unit().max(1e-12);
        let u2 = self.unit();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_across_musescore_spellings() {
        assert_eq!(norm("Trumpet_in_Bb"), norm("Trumpet in B♭"));
        assert_eq!(slugify("Ain't Misbehavin"), "aint-misbehavin");
        assert_eq!(slugify("Sång"), "sang");
        assert_eq!(norm("E-flat Boogie-Piano"), "eflatboogiepiano");
    }
}
