//! PDF loading, on small PDFs built here: real scores can't be committed.

use lopdf::{dictionary, Document, Object, Stream};
use std::io::Write;
use transcribr_input::{load_pages, PageImage};

/// A one-page PDF, one inch square, whose content stream is `content`,
/// optionally with an image XObject named /Im1.
fn one_page_pdf(content: &str, image: Option<Stream>) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
    let mut resources = dictionary! {};
    if let Some(image) = image {
        let image_id = doc.add_object(image);
        resources.set("XObject", dictionary! { "Im1" => image_id });
    }
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 72.into(), 72.into()],
        "Contents" => content_id,
        "Resources" => resources,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// An image filling the page: black left half, white right half.
fn left_half_black(width: u32) -> impl Fn(u32, u32) -> bool {
    move |x, _y| x < width / 2
}

fn load(name: &str, pdf: &[u8]) -> Vec<PageImage> {
    let dir = std::env::temp_dir().join(format!("transcribr-input-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, pdf).unwrap();
    let pages = load_pages(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    pages
}

fn assert_left_half_dark(page: &PageImage, size: u32) {
    assert_eq!(page.gray.dimensions(), (size, size));
    let at = |fx: f64, fy: f64| {
        page.gray
            .get_pixel((size as f64 * fx) as u32, (size as f64 * fy) as u32)[0]
    };
    assert!(
        at(0.25, 0.5) < 64,
        "left half should be dark, got {}",
        at(0.25, 0.5)
    );
    assert!(
        at(0.75, 0.5) > 192,
        "right half should be light, got {}",
        at(0.75, 0.5)
    );
}

const DRAW_IMAGE: &str = "q 72 0 0 72 0 0 cm /Im1 Do Q";

/// 1-bit rows, MSB first, 1 = white (DeviceGray).
fn pack_1bit(width: u32, height: u32, black: impl Fn(u32, u32) -> bool) -> Vec<u8> {
    let row_bytes = width.div_ceil(8) as usize;
    let mut data = vec![0u8; row_bytes * height as usize];
    for y in 0..height {
        for x in 0..width {
            if !black(x, y) {
                data[y as usize * row_bytes + x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    data
}

#[test]
fn vector_page_renders_at_300_dpi() {
    let pdf = one_page_pdf("0 g 0 0 36 72 re f", None);
    let pages = load("vector", &pdf);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].dpi, 300.0);
    assert_left_half_dark(&pages[0], 300);
}

#[test]
fn one_bit_flate_scan_renders_at_its_own_resolution() {
    let (w, h) = (200, 200);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(&pack_1bit(w, h, left_half_black(w)))
        .unwrap();
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1,
            "Filter" => "FlateDecode",
        },
        encoder.finish().unwrap(),
    );
    let pages = load("flate", &one_page_pdf(DRAW_IMAGE, Some(image)));
    assert_eq!(pages[0].dpi, 200.0);
    assert_left_half_dark(&pages[0], 200);
}

#[test]
fn ccitt_g4_scan_renders() {
    let (w, h) = (240u32, 240u32);
    let black = left_half_black(w);
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for y in 0..h {
        let row = (0..w).map(|x| {
            if black(x, y) {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        encoder.encode_line(row, w as u16).unwrap();
    }
    let data = encoder.finish().unwrap().finish();
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1,
            "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! { "K" => -1, "Columns" => w as i64, "Rows" => h as i64 },
        },
        data,
    );
    let pages = load("ccitt", &one_page_pdf(DRAW_IMAGE, Some(image)));
    assert_eq!(pages[0].dpi, 240.0);
    assert_left_half_dark(&pages[0], 240);
}

#[test]
fn low_resolution_scan_is_upsampled_to_the_minimum() {
    let (w, h) = (100, 100);
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1,
        },
        pack_1bit(w, h, left_half_black(w)),
    );
    let pages = load("lowres", &one_page_pdf(DRAW_IMAGE, Some(image)));
    assert_eq!(pages[0].dpi, 150.0);
    assert_left_half_dark(&pages[0], 150);
}
