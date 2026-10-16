//! Staff detection (PLAN.md §3 stage 3): horizontal run-length projection
//! finds staff-line candidate rows, which are then grouped into five-line
//! staves by uniform spacing. Staff space, read off that spacing, sets the
//! pixel scale every later stage (barlines, noteheads, ...) works in.

use image::{GrayImage, Rgb, RgbImage};
use imageproc::drawing::draw_line_segment_mut;

/// A detected five-line staff, in image-pixel coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Staff {
    /// Y coordinate of each of the five lines, top to bottom.
    pub line_ys: [f64; 5],
    /// Average gap between adjacent lines.
    pub staff_space: f64,
    /// Average staff-line thickness.
    pub line_thickness: f64,
}

impl Staff {
    pub fn top(&self) -> f64 {
        self.line_ys[0]
    }

    pub fn bottom(&self) -> f64 {
        self.line_ys[4]
    }
}

/// Detects staves in a binarized image where ink is `0` and background is
/// `255` (the convention produced by [`transcribr_input::preprocess`]).
pub fn detect_staves(binary: &GrayImage) -> Vec<Staff> {
    let lines = find_line_candidates(binary, 0.5);
    group_into_staves(&lines)
}

/// Rows whose ink count clears `line_fraction` of the image width are
/// staff-line candidates (a staff line spans almost the whole staff
/// width). Consecutive candidate rows are collapsed into one line, giving
/// its center and thickness.
fn find_line_candidates(binary: &GrayImage, line_fraction: f64) -> Vec<(f64, f64)> {
    let (width, height) = binary.dimensions();
    let min_ink = (width as f64 * line_fraction) as u32;

    let mut lines = Vec::new();
    let mut run_start: Option<usize> = None;
    for y in 0..=height as usize {
        let ink_count = if y < height as usize {
            (0..width)
                .filter(|&x| binary.get_pixel(x, y as u32)[0] == 0)
                .count() as u32
        } else {
            0
        };
        let is_line_row = y < height as usize && ink_count >= min_ink;
        match (is_line_row, run_start) {
            (true, None) => run_start = Some(y),
            (false, Some(start)) => {
                let end = y;
                lines.push(((start + end - 1) as f64 / 2.0, (end - start) as f64));
                run_start = None;
            }
            _ => {}
        }
    }
    lines
}

/// Chunks the detected lines into groups of five with near-uniform
/// spacing. A run of lines that doesn't settle into a uniform group of
/// five (noise, a brace, an incomplete staff at a page edge) is dropped
/// rather than guessed at.
fn group_into_staves(lines: &[(f64, f64)]) -> Vec<Staff> {
    if lines.len() < 5 {
        return Vec::new();
    }

    let mut gaps: Vec<f64> = lines.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_gap = gaps[gaps.len() / 2];
    let tolerance = median_gap * 0.5 + 1.0;

    let mut staves = Vec::new();
    let mut i = 0;
    while i + 5 <= lines.len() {
        let group = &lines[i..i + 5];
        let within_group_gaps: Vec<f64> = group.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let uniform = within_group_gaps
            .iter()
            .all(|g| (g - median_gap).abs() <= tolerance);

        if uniform {
            let mut line_ys = [0.0; 5];
            for (idx, (y, _)) in group.iter().enumerate() {
                line_ys[idx] = *y;
            }
            staves.push(Staff {
                line_ys,
                staff_space: within_group_gaps.iter().sum::<f64>() / within_group_gaps.len() as f64,
                line_thickness: group.iter().map(|(_, t)| t).sum::<f64>() / group.len() as f64,
            });
            i += 5;
        } else {
            i += 1;
        }
    }
    staves
}

/// Draws a colored line over each detected staff line on top of `gray`,
/// for `--debug-dir` overlays.
pub fn draw_debug_overlay(gray: &GrayImage, staves: &[Staff]) -> RgbImage {
    const OVERLAY_COLOR: Rgb<u8> = Rgb([226, 48, 29]);

    let mut out = RgbImage::from_fn(gray.width(), gray.height(), |x, y| {
        let v = gray.get_pixel(x, y)[0];
        Rgb([v, v, v])
    });
    let width = gray.width() as f32;
    for staff in staves {
        for &y in &staff.line_ys {
            draw_line_segment_mut(&mut out, (0.0, y as f32), (width, y as f32), OVERLAY_COLOR);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    fn staff_image(width: u32, top: u32, spacing: u32, thickness: u32) -> GrayImage {
        let height = top + spacing * 4 + thickness + 5;
        let mut image = GrayImage::from_pixel(width, height, Luma([255]));
        for line in 0..5 {
            let y0 = top + line * spacing;
            for y in y0..y0 + thickness {
                for x in 0..width {
                    image.put_pixel(x, y, Luma([0]));
                }
            }
        }
        image
    }

    #[test]
    fn detects_a_single_clean_staff() {
        let image = staff_image(200, 10, 12, 2);
        let staves = detect_staves(&image);
        assert_eq!(staves.len(), 1);
        let staff = &staves[0];
        assert!((staff.staff_space - 12.0).abs() < 0.5);
        assert!((staff.line_thickness - 2.0).abs() < 0.5);
        assert!((staff.top() - 11.0).abs() < 1.0);
    }

    #[test]
    fn detects_two_stacked_staves() {
        let top_staff = staff_image(200, 10, 12, 2);
        let (width, h1) = top_staff.dimensions();
        let bottom_staff = staff_image(width, 10, 12, 2);
        let gap = 40;
        let mut combined =
            GrayImage::from_pixel(width, h1 + gap + bottom_staff.height(), Luma([255]));
        for y in 0..h1 {
            for x in 0..width {
                combined.put_pixel(x, y, *top_staff.get_pixel(x, y));
            }
        }
        for y in 0..bottom_staff.height() {
            for x in 0..width {
                combined.put_pixel(x, h1 + gap + y, *bottom_staff.get_pixel(x, y));
            }
        }

        let staves = detect_staves(&combined);
        assert_eq!(staves.len(), 2);
        assert!(staves[1].top() > staves[0].bottom());
    }

    #[test]
    fn blank_page_has_no_staves() {
        let image = GrayImage::from_pixel(100, 100, Luma([255]));
        assert_eq!(detect_staves(&image).len(), 0);
    }
}
