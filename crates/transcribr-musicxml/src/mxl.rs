use std::io::{Read, Write};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::tree::Element;

#[derive(Error, Debug)]
pub enum MxlError {
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("there is no score in it")]
    NoScore,
}

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container>
  <rootfiles>
    <rootfile full-path="score.musicxml" media-type="application/vnd.recordare.musicxml+xml"/>
  </rootfiles>
</container>
"#;

/// Wraps `musicxml` (the uncompressed document text) into a `.mxl`
/// container: a zip file with the required `META-INF/container.xml`
/// pointing at the score.
pub fn write_mxl(musicxml: &str) -> Result<Vec<u8>, MxlError> {
    let mut buf = Vec::new();
    {
        let mut zip = ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("META-INF/container.xml", options)?;
        zip.write_all(CONTAINER_XML.as_bytes())?;

        zip.start_file("score.musicxml", options)?;
        zip.write_all(musicxml.as_bytes())?;

        zip.finish()?;
    }
    Ok(buf)
}

/// The score in a `.mxl` container, as its bytes: the file that
/// `META-INF/container.xml` names first.
pub fn read_mxl(mxl: &[u8]) -> Result<Vec<u8>, MxlError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(mxl))?;
    let mut read = |name: &str| -> Result<Vec<u8>, MxlError> {
        let mut bytes = Vec::new();
        zip.by_name(name)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let container = read("META-INF/container.xml")?;
    let container = Element::parse(&String::from_utf8_lossy(&container)).ok();
    let path = container
        .as_ref()
        .and_then(|c| c.find("rootfiles")?.find("rootfile")?.get("full-path"))
        .ok_or(MxlError::NoScore)?;
    read(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn produces_a_readable_zip_with_expected_entries() {
        let bytes = write_mxl("<score-partwise version=\"4.0\"/>").unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<_> = archive.file_names().map(|s| s.to_string()).collect();
        assert!(names.contains(&"META-INF/container.xml".to_string()));
        assert!(names.contains(&"score.musicxml".to_string()));
        let mut score_file = archive.by_name("score.musicxml").unwrap();
        let mut contents = String::new();
        std::io::Read::read_to_string(&mut score_file, &mut contents).unwrap();
        assert!(contents.contains("score-partwise"));
    }

    #[test]
    fn reads_back_the_score_it_wrote() {
        let score = "<score-partwise version=\"4.0\"/>";
        let mxl = write_mxl(score).unwrap();
        assert_eq!(read_mxl(&mxl).unwrap(), score.as_bytes());
        assert!(read_mxl(b"not a zip").is_err());
    }
}
