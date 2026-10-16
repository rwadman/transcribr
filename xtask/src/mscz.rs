//! Rewriting a copy of a .mscz before MuseScore renders it.

use anyhow::{Context, Result};
use regex::Regex;
use std::io::{Cursor, Read, Write};

/// Force page layout. A score saved in continuous view exports as one panoramic strip
/// (seen: 53890×3520 px) instead of pages. Returns the new bytes and whether anything changed.
pub fn page_layout(mscz: &[u8]) -> Result<(Vec<u8>, bool)> {
    let layout = Regex::new(r"\s*<layoutMode>[^<]*</layoutMode>").unwrap();
    let view = Regex::new(r#""viewMode"\s*:\s*"[^"]*""#).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(mscz)).context("reading .mscz as zip")?;
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut changed = false;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let name = f.name().to_string();
        if f.is_dir() {
            out.add_directory(name, opts)?;
            continue;
        }
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        if name.ends_with(".mscx") || name == "viewsettings.json" {
            let text = String::from_utf8_lossy(&data);
            let new = if name.ends_with(".mscx") {
                layout.replace_all(&text, "")
            } else {
                view.replace_all(&text, r#""viewMode": "page""#)
            };
            if new != text {
                changed = true;
                data = new.into_owned().into_bytes();
            }
        }
        out.start_file(name, opts)?;
        out.write_all(&data)?;
    }
    Ok((out.finish()?.into_inner(), changed))
}
