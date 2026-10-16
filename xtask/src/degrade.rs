//! Page image post-processing: flatten MuseScore PNGs, and make deterministic scan-like copies.

use crate::util::{seed_of, Rng};
use anyhow::{Context, Result};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, ColorType, GrayImage, Luma};
use imageproc::geometric_transformations::{rotate_about_center, Interpolation};
use serde::{Deserialize, Serialize};
use std::io::BufWriter;
use std::path::Path;

/// Composite onto white and store as 8-bit grayscale. Returns false if the file already was.
pub fn flatten_png(path: &Path) -> Result<bool> {
    let img = image::open(path).with_context(|| format!("opening {}", path.display()))?;
    if img.color() == ColorType::L8 {
        return Ok(false);
    }
    let rgba = img.to_rgba8();
    let gray = GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let l = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        let a = a as f32 / 255.0;
        Luma([(l * a + 255.0 * (1.0 - a)).round() as u8])
    });
    gray.save(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(true)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DegradeParams {
    pub page: usize,
    /// resolution relative to the clean render (0.5 = 150 dpi from 300)
    pub scale: f64,
    pub rotate_deg: f64,
    pub blur_sigma: f64,
    pub noise_sigma: f64,
    /// how much darker the far corner is (uneven lighting), 0..1
    pub light_falloff: f64,
    pub specks: usize,
    pub jpeg_quality: u8,
}

/// Parameters depend only on the unit id and page, so a rebuild produces the same images.
pub fn params_for(unit_id: &str, page: usize) -> DegradeParams {
    let mut r = Rng::new(seed_of(&format!("{unit_id}#{page}")));
    DegradeParams {
        page,
        scale: r.range(0.5, 1.0),
        rotate_deg: r.range(-1.5, 1.5),
        blur_sigma: r.range(0.0, 1.2),
        noise_sigma: r.range(2.0, 8.0),
        light_falloff: r.range(0.0, 0.3),
        specks: r.range(200.0, 1500.0) as usize,
        jpeg_quality: r.range(40.0, 75.0) as u8,
    }
}

pub fn degrade(src: &Path, out: &Path, p: &DegradeParams, unit_id: &str) -> Result<()> {
    let img = image::open(src)
        .with_context(|| format!("opening {}", src.display()))?
        .to_luma8();
    let (w, h) = img.dimensions();
    let (nw, nh) = (
        ((w as f64) * p.scale).round() as u32,
        ((h as f64) * p.scale).round() as u32,
    );
    let mut img = image::imageops::resize(&img, nw.max(1), nh.max(1), FilterType::Triangle);
    img = rotate_about_center(
        &img,
        p.rotate_deg.to_radians() as f32,
        Interpolation::Bilinear,
        Luma([255]),
    );
    if p.blur_sigma > 0.3 {
        img = imageproc::filter::gaussian_blur_f32(&img, p.blur_sigma as f32);
    }
    let mut r = Rng::new(seed_of(&format!("{unit_id}#{}#pixels", p.page)));
    let (cx, cy) = (r.range(0.0, nw as f64), r.range(0.0, nh as f64));
    let diag = ((nw as f64).powi(2) + (nh as f64).powi(2)).sqrt();
    for (x, y, px) in img.enumerate_pixels_mut() {
        let d = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt() / diag;
        let v = px.0[0] as f64 * (1.0 - p.light_falloff * d) + r.gauss() * p.noise_sigma;
        px.0[0] = v.clamp(0.0, 255.0) as u8;
    }
    for _ in 0..p.specks {
        let (x, y) = ((r.unit() * nw as f64) as u32, (r.unit() * nh as f64) as u32);
        let size = if r.unit() < 0.8 { 1 } else { 2 };
        for dy in 0..size {
            for dx in 0..size {
                if x + dx < nw && y + dy < nh {
                    img.put_pixel(x + dx, y + dy, Luma([(r.range(20.0, 90.0)) as u8]));
                }
            }
        }
    }
    let mut f = BufWriter::new(std::fs::File::create(out)?);
    JpegEncoder::new_with_quality(&mut f, p.jpeg_quality).encode_image(&img)?;
    Ok(())
}
