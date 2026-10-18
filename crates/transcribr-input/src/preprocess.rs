//! Grayscale → binary → deskewed → denoised, as laid out in PLAN.md §3
//! stage 2. Binary images follow one convention throughout: ink is `0`
//! (black), background is `255` (white).

use image::{GrayImage, Luma};
use imageproc::geometric_transformations::{rotate_about_center, Border, Interpolation};

/// Adaptive binarization via Sauvola's method: a pixel is ink if it is
/// darker than a threshold computed from the local mean and standard
/// deviation in a `window`-wide square around it. Unlike a single global
/// threshold, this copes with uneven lighting and scan shading.
///
/// `k` controls sensitivity (Sauvola's paper uses 0.2–0.5); higher `k`
/// requires more local contrast before a pixel counts as ink.
pub fn binarize_sauvola(image: &GrayImage, window: u32, k: f64) -> GrayImage {
    let (width, height) = image.dimensions();
    let radius = (window / 2).max(1) as i64;
    let w = width as i64;
    let h = height as i64;
    let stride = width as usize + 1;

    // Integral images of intensity and intensity² give the mean and
    // variance of any rectangular window in O(1) per pixel.
    let mut sum = vec![0f64; stride * (height as usize + 1)];
    let mut sum_sq = vec![0f64; stride * (height as usize + 1)];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let v = image.get_pixel(x as u32, y as u32)[0] as f64;
            let idx = (y + 1) * stride + (x + 1);
            sum[idx] = v + sum[idx - 1] + sum[idx - stride] - sum[idx - stride - 1];
            sum_sq[idx] = v * v + sum_sq[idx - 1] + sum_sq[idx - stride] - sum_sq[idx - stride - 1];
        }
    }
    let window_sum = |table: &[f64], x0: i64, y0: i64, x1: i64, y1: i64| -> f64 {
        let x0 = x0.clamp(0, w) as usize;
        let y0 = y0.clamp(0, h) as usize;
        let x1 = x1.clamp(0, w) as usize;
        let y1 = y1.clamp(0, h) as usize;
        table[y1 * stride + x1] - table[y0 * stride + x1] - table[y1 * stride + x0]
            + table[y0 * stride + x0]
    };

    const DYNAMIC_RANGE: f64 = 128.0;
    let mut out = GrayImage::new(width, height);
    for y in 0..h {
        let (y0, y1) = (y - radius, y + radius + 1);
        for x in 0..w {
            let (x0, x1) = (x - radius, x + radius + 1);
            let area = ((x1.clamp(0, w)) - (x0.clamp(0, w))) as f64
                * ((y1.clamp(0, h)) - (y0.clamp(0, h))) as f64;
            let mean = window_sum(&sum, x0, y0, x1, y1) / area;
            let variance = (window_sum(&sum_sq, x0, y0, x1, y1) / area - mean * mean).max(0.0);
            let threshold = mean * (1.0 + k * (variance.sqrt() / DYNAMIC_RANGE - 1.0));

            let v = image.get_pixel(x as u32, y as u32)[0] as f64;
            let ink = v < threshold;
            out.put_pixel(x as u32, y as u32, Luma([if ink { 0 } else { 255 }]));
        }
    }
    out
}

/// Finds the small rotation that best aligns staff lines horizontally,
/// and returns the rotated image along with the angle (degrees,
/// clockwise) it applied. Searches coarse-to-fine, scoring each candidate
/// angle by how peaked its horizontal ink projection is: staff lines
/// produce sharp spikes in that projection only when they're level.
pub fn deskew(binary: &GrayImage) -> (GrayImage, f64) {
    let coarse = search_best_angle(binary, -5.0, 5.0, 0.5);
    let fine = search_best_angle(binary, coarse - 0.5, coarse + 0.5, 0.1);
    (rotate_degrees(binary, fine), fine)
}

/// `image` turned by `degrees` about its center, as [`deskew`] turns a
/// page, but smoothly (bilinear) for showing a scan to a person rather
/// than for recognition. The size stays the same, so positions found on
/// the deskewed page hold on this one.
pub fn straighten(image: &GrayImage, degrees: f64) -> GrayImage {
    if degrees == 0.0 {
        return image.clone();
    }
    rotate_about_center(
        image,
        degrees.to_radians() as f32,
        Interpolation::Bilinear,
        Border::Constant(Luma([255u8])),
    )
}

fn search_best_angle(binary: &GrayImage, from: f64, to: f64, step: f64) -> f64 {
    let steps = (((to - from) / step).round() as i64).max(0);
    let mut best_angle = from;
    let mut best_score = f64::MIN;
    for i in 0..=steps {
        let angle = from + i as f64 * step;
        let rotated = rotate_degrees(binary, angle);
        let score = row_projection_peakiness(&rotated);
        // Nearest-neighbor rotation can make several small angles score
        // identically (the line doesn't move far enough to cross a pixel
        // boundary); among ties, prefer the angle closest to zero.
        let tie = (score - best_score).abs() <= best_score.abs() * 1e-9;
        if score > best_score && !tie {
            best_score = score;
            best_angle = angle;
        } else if tie && angle.abs() < best_angle.abs() {
            best_angle = angle;
        }
    }
    best_angle
}

fn rotate_degrees(binary: &GrayImage, degrees: f64) -> GrayImage {
    if degrees == 0.0 {
        return binary.clone();
    }
    rotate_about_center(
        binary,
        degrees.to_radians() as f32,
        Interpolation::Nearest,
        Border::Constant(Luma([255u8])),
    )
}

fn row_projection_peakiness(image: &GrayImage) -> f64 {
    let (width, height) = image.dimensions();
    let mut variance_sum = 0.0;
    let mut counts = vec![0u32; height as usize];
    for y in 0..height {
        let mut count = 0u32;
        for x in 0..width {
            if image.get_pixel(x, y)[0] == 0 {
                count += 1;
            }
        }
        counts[y as usize] = count;
    }
    let mean = counts.iter().sum::<u32>() as f64 / counts.len().max(1) as f64;
    for &c in &counts {
        let d = c as f64 - mean;
        variance_sum += d * d;
    }
    variance_sum
}

/// Removes isolated speckle noise with a 3×3 median filter, without
/// erasing staff lines or stems (both wider than the filter radius).
///
/// Expects a binary image. There the median is a vote — a pixel is ink if
/// at least 5 of the 9 pixels around it are — which is much cheaper than a
/// general median. Edges are padded by repeating the border pixels, as
/// `imageproc`'s median filter does.
pub fn denoise(image: &GrayImage) -> GrayImage {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w == 0 || h == 0 {
        return image.clone();
    }
    let ink: Vec<u8> = image.as_raw().iter().map(|&v| (v == 0) as u8).collect();
    let mut column_sums = vec![0u8; w];
    let mut out = vec![255u8; w * h];
    for y in 0..h {
        let rows = [y.saturating_sub(1), y, (y + 1).min(h - 1)];
        for (x, sum) in column_sums.iter_mut().enumerate() {
            *sum = rows.iter().map(|&r| ink[r * w + x]).sum();
        }
        for x in 0..w {
            let votes =
                column_sums[x.saturating_sub(1)] + column_sums[x] + column_sums[(x + 1).min(w - 1)];
            if votes >= 5 {
                out[y * w + x] = 0;
            }
        }
    }
    GrayImage::from_raw(w as u32, h as u32, out).expect("buffer is w * h")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkerboard(size: u32) -> GrayImage {
        GrayImage::from_fn(size, size, |x, y| {
            Luma([if (x + y) % 2 == 0 { 0 } else { 255 }])
        })
    }

    #[test]
    fn sauvola_preserves_dimensions() {
        let image = checkerboard(40);
        let out = binarize_sauvola(&image, 15, 0.2);
        assert_eq!(out.dimensions(), image.dimensions());
    }

    #[test]
    fn sauvola_keeps_a_solid_dark_block_dark() {
        // A notehead-sized dark block, small enough relative to the
        // window that the window around its center still sees the
        // surrounding white — giving the local contrast Sauvola needs.
        let mut image = GrayImage::from_pixel(60, 60, Luma([250]));
        for y in 20..30 {
            for x in 20..30 {
                image.put_pixel(x, y, Luma([10]));
            }
        }
        let out = binarize_sauvola(&image, 25, 0.2);
        assert_eq!(out.get_pixel(25, 25)[0], 0);
        assert_eq!(out.get_pixel(5, 5)[0], 255);
    }

    #[test]
    fn deskew_of_level_lines_is_a_noop_rotation() {
        let mut image = GrayImage::from_pixel(100, 100, Luma([255]));
        for x in 0..100 {
            image.put_pixel(x, 50, Luma([0]));
        }
        let (_, angle) = deskew(&image);
        assert!(angle.abs() < 0.2, "expected ~0 degrees, got {angle}");
    }

    #[test]
    fn denoise_matches_a_true_median_on_binary_images() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for (width, height) in [(1, 1), (1, 7), (9, 1), (37, 23)] {
            let image = GrayImage::from_fn(width, height, |_, _| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                Luma([if state.is_multiple_of(3) { 0 } else { 255 }])
            });
            assert_eq!(
                denoise(&image),
                imageproc::filter::median_filter(&image, 1, 1),
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn denoise_removes_a_single_pixel_speckle() {
        let mut image = GrayImage::from_pixel(20, 20, Luma([255]));
        image.put_pixel(10, 10, Luma([0]));
        let out = denoise(&image);
        assert_eq!(out.get_pixel(10, 10)[0], 255);
    }
}
