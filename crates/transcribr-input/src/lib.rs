//! Loads sheet-music pages from image files and PDFs as grayscale raster
//! images, ready for preprocessing (see [`preprocess`]) and staff detection.

pub mod preprocess;

use std::path::{Path, PathBuf};

use image::GrayImage;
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
    #[error(
        "page {page} has no embedded raster image; it is a vector page, \
         and rendering vector PDF pages is not implemented yet"
    )]
    NoEmbeddedImage { page: u32 },
    #[error("page {page} image uses an unsupported encoding: {detail}")]
    UnsupportedImageEncoding { page: u32, detail: String },
}

/// Loads every page of `path` as a grayscale raster image.
///
/// Image files (PNG/JPEG/TIFF/BMP) load directly. PDFs are handled by
/// extracting each page's embedded raster image (scanned PDFs); a PDF page
/// with no embedded image is a vector page and is reported as such, since
/// rendering vector pages needs a PDF rendering engine we don't have yet.
pub fn load_pages(path: &Path) -> Result<Vec<PageImage>, InputError> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") | Some("jpg") | Some("jpeg") | Some("tif") | Some("tiff") | Some("bmp") => {
            let image = image::open(path)?;
            Ok(vec![PageImage {
                gray: image.to_luma8(),
                dpi: DEFAULT_DPI,
            }])
        }
        Some("pdf") => load_pdf(path),
        _ => Err(InputError::UnsupportedExtension(extension)),
    }
}

fn load_pdf(path: &Path) -> Result<Vec<PageImage>, InputError> {
    let doc = lopdf::Document::load(path).map_err(|e| InputError::Pdf(e.to_string()))?;
    let mut pages = Vec::new();
    for (page_num, page_id) in doc.get_pages() {
        let page_images = doc
            .get_page_images(page_id)
            .map_err(|e| InputError::Pdf(e.to_string()))?;
        let Some(pdf_image) = page_images.into_iter().next() else {
            return Err(InputError::NoEmbeddedImage { page: page_num });
        };
        let gray = decode_pdf_image(&pdf_image, page_num)?;
        let dpi = page_dpi(&doc, page_id, pdf_image.width as f64).unwrap_or(DEFAULT_DPI);
        pages.push(PageImage { gray, dpi });
    }
    Ok(pages)
}

fn decode_pdf_image(
    image: &lopdf::xobject::PdfImage,
    page_num: u32,
) -> Result<GrayImage, InputError> {
    let filters = image.filters.clone().unwrap_or_default();

    if filters.iter().any(|f| f == "DCTDecode") {
        return Ok(image::load_from_memory(image.content)?.to_luma8());
    }

    let width = image.width.max(0) as u32;
    let height = image.height.max(0) as u32;
    let bits_per_component = image.bits_per_component.unwrap_or(8);
    if bits_per_component == 8 {
        let pixel_count = width as usize * height as usize;
        if image.content.len() == pixel_count {
            if let Some(gray) = GrayImage::from_raw(width, height, image.content.to_vec()) {
                return Ok(gray);
            }
        } else if image.content.len() == pixel_count * 3 {
            if let Some(rgb) = image::RgbImage::from_raw(width, height, image.content.to_vec()) {
                return Ok(image::DynamicImage::ImageRgb8(rgb).to_luma8());
            }
        }
    }

    Err(InputError::UnsupportedImageEncoding {
        page: page_num,
        detail: format!("filters={filters:?}, bits_per_component={bits_per_component}"),
    })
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
