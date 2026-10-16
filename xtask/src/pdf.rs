//! Just enough PDF inspection to sort inputs into tiers: page count, producer, scan or vector.

use lopdf::{Document, Object};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PdfInfo {
    pub pages: usize,
    pub producer: String,
    pub images: usize,
    pub fonts: usize,
    /// "vector", "scan" (page images, no fonts), "mixed" or "unknown" (couldn't parse)
    pub kind: String,
    pub musescore: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn decode_pdf_string(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

pub fn inspect(bytes: &[u8]) -> PdfInfo {
    let doc = match Document::load_mem(bytes) {
        Ok(d) => d,
        Err(e) => return scan_raw(bytes, e.to_string()),
    };
    let pages = doc.get_pages().len();

    let mut producer = Vec::new();
    let info = doc.trailer.get(b"Info").ok().and_then(|o| match o {
        Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_dict().ok()),
        Object::Dictionary(d) => Some(d),
        _ => None,
    });
    if let Some(d) = info {
        for key in [b"Producer".as_slice(), b"Creator".as_slice()] {
            if let Ok(Object::String(s, _)) = d.get(key) {
                let v = decode_pdf_string(s).trim().to_string();
                if !v.is_empty() && !producer.contains(&v) {
                    producer.push(v);
                }
            }
        }
    }
    let producer = producer.join(" / ");

    let (mut images, mut fonts) = (0, 0);
    for obj in doc.objects.values() {
        let d = match obj {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => continue,
        };
        if matches!(d.get(b"Subtype"), Ok(Object::Name(n)) if n.as_slice() == b"Image".as_slice()) {
            images += 1;
        }
        if matches!(d.get(b"Type"), Ok(Object::Name(n)) if n.as_slice() == b"Font".as_slice()) {
            fonts += 1;
        }
    }
    PdfInfo {
        pages,
        musescore: producer.contains("MuseScore"),
        producer,
        images,
        fonts,
        kind: kind_of(images, fonts).into(),
        error: None,
    }
}

fn kind_of(images: usize, fonts: usize) -> &'static str {
    match (images > 0, fonts > 0) {
        (true, false) => "scan",
        (true, true) => "mixed",
        _ => "vector",
    }
}

/// Fallback for PDFs lopdf rejects (e.g. the slightly malformed cross-reference tables Qt writes,
/// which viewers repair silently). Reads uncompressed object dictionaries straight from the bytes.
fn scan_raw(bytes: &[u8], lopdf_error: String) -> PdfInfo {
    let count = |re: &str| {
        regex::bytes::Regex::new(re)
            .unwrap()
            .find_iter(bytes)
            .count()
    };
    let pages = count(r"/Type\s*/Page\b");
    let images = count(r"/Subtype\s*/Image\b");
    let fonts = count(r"/Type\s*/Font\b");
    let mut producer = Vec::new();
    for key in ["Producer", "Creator"] {
        let re = regex::bytes::Regex::new(&format!(r"/{key}\s*\(")).unwrap();
        if let Some(m) = re.find(bytes) {
            let v = decode_pdf_string(&literal_string(&bytes[m.end()..]))
                .trim()
                .to_string();
            if !v.is_empty() && !producer.contains(&v) {
                producer.push(v);
            }
        }
    }
    let producer = producer.join(" / ");
    if pages == 0 {
        return PdfInfo {
            pages,
            producer,
            images,
            fonts,
            kind: "unknown".into(),
            musescore: false,
            error: Some(lopdf_error),
        };
    }
    PdfInfo {
        pages,
        musescore: producer.contains("MuseScore"),
        producer,
        images,
        fonts,
        kind: kind_of(images, fonts).into(),
        error: Some(format!("{lopdf_error} (read with the fallback scanner)")),
    }
}

/// Body of a PDF literal string, starting just after its opening parenthesis.
fn literal_string(b: &[u8]) -> Vec<u8> {
    let (mut out, mut depth, mut i) = (Vec::new(), 1, 0);
    while i < b.len() {
        match b[i] {
            b'\\' if i + 1 < b.len() => {
                i += 1;
                match b[i] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    d @ b'0'..=b'7' => {
                        let mut v = (d - b'0') as u32;
                        for _ in 0..2 {
                            if i + 1 < b.len() && (b'0'..=b'7').contains(&b[i + 1]) {
                                i += 1;
                                v = v * 8 + (b[i] - b'0') as u32;
                            }
                        }
                        out.push(v as u8);
                    }
                    b'\r' | b'\n' => {}
                    c => out.push(c),
                }
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                out.push(b')');
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    /// `TRANSCRIBR_PDF=path cargo test -p xtask inspect_one -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn inspect_one() {
        let path = std::env::var("TRANSCRIBR_PDF").expect("set TRANSCRIBR_PDF");
        println!("{:#?}", super::inspect(&std::fs::read(path).unwrap()));
    }
}
