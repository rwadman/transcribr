//! Content statistics for a ground-truth MusicXML file.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub parts: usize,
    pub measures: usize,
    pub notes: usize,
    pub rests: usize,
    pub chord_notes: usize,
    pub grace_notes: usize,
    pub tuplets: usize,
    pub accidentals: usize,
    pub multi_rests: usize,
    pub ties: usize,
    pub chord_symbols: usize,
    pub transposing: bool,
}

pub fn stats(path: &Path) -> Result<Stats> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(&text, opt)
        .with_context(|| format!("parsing {}", path.display()))?;
    let root = doc.root_element();
    if !root.has_tag_name("score-partwise") {
        bail!(
            "{}: root is <{}>, expected <score-partwise>",
            path.display(),
            root.tag_name().name()
        );
    }
    let parts: Vec<_> = root.children().filter(|n| n.has_tag_name("part")).collect();
    let mut s = Stats {
        parts: parts.len(),
        measures: parts
            .first()
            .map(|p| p.children().filter(|n| n.has_tag_name("measure")).count())
            .unwrap_or(0),
        ..Default::default()
    };
    for n in root.descendants() {
        match n.tag_name().name() {
            "note" => {
                if n.children().any(|c| c.has_tag_name("rest")) {
                    s.rests += 1;
                } else {
                    s.notes += 1;
                    if n.children().any(|c| c.has_tag_name("chord")) {
                        s.chord_notes += 1;
                    }
                    if n.children().any(|c| c.has_tag_name("grace")) {
                        s.grace_notes += 1;
                    }
                }
            }
            "tuplet" if n.attribute("type") == Some("start") => s.tuplets += 1,
            "tie" if n.attribute("type") == Some("start") => s.ties += 1,
            "accidental" => s.accidentals += 1,
            "multiple-rest" => s.multi_rests += 1,
            "harmony" => s.chord_symbols += 1,
            "transpose" => s.transposing = true,
            _ => {}
        }
    }
    if s.measures == 0 {
        bail!("{}: no measures", path.display());
    }
    Ok(s)
}
