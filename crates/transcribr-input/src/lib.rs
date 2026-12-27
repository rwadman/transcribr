//! Loads sheet-music pages from image files and PDFs as grayscale raster
//! images, ready for preprocessing (see [`preprocess`]) and staff detection.

pub mod flatten;
pub mod geometry;
pub mod preprocess;

use std::path::{Path, PathBuf};

use image::{GrayImage, ImageDecoder};
use thiserror::Error;

const DEFAULT_DPI: f64 = 300.0;

/// One rasterized page: a grayscale image plus the resolution it was
/// captured or rendered at, which sets the pixel scale for every later
/// stage (staff space, symbol sizes, ...).
pub struct PageImage {
    pub gray: GrayImage,
    pub dpi: f64,
}

#[derive(Debug, Error)]
pub enum InputError {
    #[error("unsupported file extension: {0:?}")]
    UnsupportedExtension(Option<String>),
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to decode image: {0}")]
    Image(#[from] image::ImageError),
    #[error("failed to parse PDF: {0}")]
    Pdf(String),
}

/// Loads every page of `path` as a grayscale raster image.
///
/// Image files (PNG/JPEG/TIFF/BMP) load directly. PDF pages are rasterized,
/// whether they hold vector music or a scan (including 1-bit JBIG2/CCITT).
pub fn load_pages(path: &Path) -> Result<Vec<PageImage>, InputError> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") | Some("jpg") | Some("jpeg") | Some("tif") | Some("tiff") | Some("bmp") => {
            // Cameras save the picture as the sensor lies, and note beside
            // it which way is up.
            let mut decoder = image::ImageReader::open(path)
                .and_then(|r| r.with_guessed_format())
                .map_err(image::ImageError::IoError)?
                .into_decoder()?;
            let orientation = decoder
                .orientation()
                .unwrap_or(image::metadata::Orientation::NoTransforms);
            let mut image = image::DynamicImage::from_decoder(decoder)?;
            image.apply_orientation(orientation);
            Ok(vec![PageImage {
                gray: image.to_luma8(),
                dpi: DEFAULT_DPI,
            }])
        }
        Some("pdf") => load_pdf(path),
        _ => Err(InputError::UnsupportedExtension(extension)),
    }
}

/// Scans are rendered at their own resolution (within these bounds), so the
/// rasterizer doesn't resample them; vector pages at [`DEFAULT_DPI`].
const MIN_SCAN_DPI: f64 = 150.0;
const MAX_SCAN_DPI: f64 = 600.0;

fn load_pdf(path: &Path) -> Result<Vec<PageImage>, InputError> {
    let data = std::fs::read(path).map_err(|source| InputError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let scan_dpis = scan_dpis(&data);
    let pdf = hayro::hayro_syntax::Pdf::new(data).map_err(|e| InputError::Pdf(format!("{e:?}")))?;
    let cache = hayro::RenderCache::new();
    let interpreter = hayro::hayro_interpret::InterpreterSettings {
        render_annotations: false,
        ..Default::default()
    };
    let pages = pdf.pages();
    if pages.is_empty() {
        return Err(InputError::Pdf("the PDF has no pages".into()));
    }
    let mut out = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        let dpi = scan_dpis
            .get(index)
            .copied()
            .flatten()
            .map_or(DEFAULT_DPI, |d| d.clamp(MIN_SCAN_DPI, MAX_SCAN_DPI));
        let scale = (dpi / 72.0) as f32;
        let pixmap = hayro::render(
            page,
            &cache,
            &interpreter,
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        );
        out.push(PageImage {
            gray: pixmap_to_gray(&pixmap),
            dpi,
        });
    }
    Ok(out)
}

fn pixmap_to_gray(pixmap: &hayro::vello_cpu::Pixmap) -> GrayImage {
    // The background is opaque white, so premultiplied RGB is plain RGB.
    let luma = pixmap
        .data()
        .iter()
        .map(|p| ((p.r as u32 * 299 + p.g as u32 * 587 + p.b as u32 * 114) / 1000) as u8)
        .collect();
    GrayImage::from_raw(pixmap.width() as u32, pixmap.height() as u32, luma)
        .expect("pixmap has width * height pixels")
}

/// For each page, the resolution of its embedded scan, or `None` for a vector page.
/// Only a hint: if lopdf can't read the file, every page renders at the default.
fn scan_dpis(data: &[u8]) -> Vec<Option<f64>> {
    let Ok(doc) = lopdf::Document::load_mem(data) else {
        return Vec::new();
    };
    doc.get_pages()
        .into_values()
        .map(|page_id| {
            let image = doc.get_page_images(page_id).ok()?.into_iter().next()?;
            page_dpi(&doc, page_id, image.width as f64)
        })
        .collect()
}

fn page_dpi(doc: &lopdf::Document, page_id: (u32, u16), image_width_px: f64) -> Option<f64> {
    let page = doc.get_dictionary(page_id).ok()?;
    let media_box = page.get(b"MediaBox").ok()?.as_array().ok()?;
    let x0 = object_as_f64(media_box.first()?)?;
    let x1 = object_as_f64(media_box.get(2)?)?;
    let width_pt = (x1 - x0).abs();
    if width_pt <= 0.0 {
        return None;
    }
    Some(image_width_px / (width_pt / 72.0))
}

fn object_as_f64(object: &lopdf::Object) -> Option<f64> {
    match object {
        lopdf::Object::Integer(i) => Some(*i as f64),
        lopdf::Object::Real(r) => Some(*r as f64),
        _ => None,
    }
}
