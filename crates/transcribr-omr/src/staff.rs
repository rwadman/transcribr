//! Staff detection (PLAN.md §3 stage 3): horizontal run-length projection
//! finds staff-line candidate rows, which are then grouped into five-line
//! staves by uniform spacing. Staff space, read off that spacing, sets the
//! pixel scale every later stage works in.

use image::GrayImage;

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
/// `255` (the convention produced by `transcribr_input::preprocess`).
pub fn detect_staves(binary: &GrayImage) -> Vec<Staff> {
    let min_run = (binary.width() as f64 * 0.08).max(20.0) as u32;
    let lines = find_line_candidates(binary, min_run);
    group_into_staves(&lines)
}

/// Rows containing a long horizontal ink run are staff-line candidates.
/// The run length, not the row's total ink, is what counts: a short
/// staff (a one-measure final system) still has long runs, while a row
/// of text has a lot of ink but only short runs. Consecutive candidate
/// rows are collapsed into one line.
fn find_line_candidates(binary: &GrayImage, min_run: u32) -> Vec<Line> {
    let (width, height) = binary.dimensions();
    let runs: Vec<u32> = (0..height).map(|y| longest_run(binary, y, width)).collect();
    let thickness = typical_line_thickness(binary);

    let mut lines = Vec::new();
    let mut run_start: Option<u32> = None;
    for y in 0..=height {
        match (y < height && runs[y as usize] >= min_run, run_start) {
            (true, None) => run_start = Some(y),
            (false, Some(start)) => {
                let (center, thickness) = refine_band(binary, start, y, thickness);
                let length = runs[start as usize..y as usize]
                    .iter()
                    .copied()
                    .max()
                    .unwrap_or(0);
                lines.push(Line {
                    center,
                    thickness,
                    length,
                });
                run_start = None;
            }
            _ => {}
        }
    }
    lines
}

/// A staff-line candidate: center row, thickness, and its longest run.
#[derive(Clone, Copy, Debug)]
struct Line {
    center: f64,
    thickness: f64,
    length: u32,
}

/// The most common vertical ink run on the page. Staff lines are by far
/// the most frequent vertical runs in music, so this is their thickness.
fn typical_line_thickness(binary: &GrayImage) -> u32 {
    let (width, height) = binary.dimensions();
    let mut histogram = vec![0u32; height as usize + 1];
    for x in (0..width).step_by(3) {
        let mut run = 0;
        for y in 0..=height {
            if y < height && binary.get_pixel(x, y)[0] == 0 {
                run += 1;
            } else if run > 0 {
                histogram[run] += 1;
                run = 0;
            }
        }
    }
    histogram
        .iter()
        .enumerate()
        .max_by_key(|&(_, count)| *count)
        .map(|(run, _)| run as u32)
        .unwrap_or(1)
        .max(1)
}

/// Collapses candidate rows `start..end` into one line. A band much
/// thicker than a staff line is a line merged with something lying along
/// it (a multi-bar rest's bar, a horizontal beam); the line itself is
/// then the rows that still have plenty of thin ink, i.e. ink whose
/// vertical run is no thicker than a staff line.
fn refine_band(binary: &GrayImage, start: u32, end: u32, thickness: u32) -> (f64, f64) {
    let band = end - start;
    if band <= 2 * thickness + 1 {
        return ((start + end - 1) as f64 / 2.0, band as f64);
    }
    let max_thin = 2 * thickness + 1;
    let thin_counts: Vec<u32> = (start..end)
        .map(|y| {
            (0..binary.width())
                .filter(|&x| {
                    binary.get_pixel(x, y)[0] == 0
                        && vertical_run(binary, x, y, max_thin + 1) <= max_thin
                })
                .count() as u32
        })
        .collect();
    let most = thin_counts.iter().copied().max().unwrap_or(0);
    if most == 0 {
        return ((start + end - 1) as f64 / 2.0, thickness as f64);
    }
    let rows: Vec<u32> = (start..end)
        .zip(&thin_counts)
        .filter(|&(_, &count)| count * 2 >= most)
        .map(|(y, _)| y)
        .collect();
    let center = rows.iter().sum::<u32>() as f64 / rows.len() as f64;
    (center, rows.len() as f64)
}

/// Length of the vertical ink run through `(x, y)`, counting no further
/// than `cap` (enough to tell thin from thick).
fn vertical_run(binary: &GrayImage, x: u32, y: u32, cap: u32) -> u32 {
    let ink = |yy: u32| binary.get_pixel(x, yy)[0] == 0;
    let mut length = 1;
    let mut up = y;
    while up > 0 && ink(up - 1) && length < cap {
        up -= 1;
        length += 1;
    }
    let mut down = y;
    while down + 1 < binary.height() && ink(down + 1) && length < cap {
        down += 1;
        length += 1;
    }
    length
}

/// Longest horizontal ink run in row `y`, bridging gaps of up to two
/// pixels (binarization noise breaks lines on scans).
fn longest_run(binary: &GrayImage, y: u32, width: u32) -> u32 {
    const MAX_GAP: u32 = 2;
    let mut best = 0;
    let mut start: Option<u32> = None;
    let mut last_ink = 0;
    for x in 0..width {
        if binary.get_pixel(x, y)[0] != 0 {
            continue;
        }
        match start {
            Some(s) if x - last_ink <= MAX_GAP + 1 => best = best.max(x - s + 1),
            _ => {
                start = Some(x);
                best = best.max(1);
            }
        }
        last_ink = x;
    }
    best
}

/// Takes five consecutive lines as a staff when they are evenly spaced
/// and thin compared to their spacing. Each candidate group is judged on
/// its own spacing, so staves of different sizes on one page (a cue
/// staff, an ossia) and stray long lines (a horizontal beam, a text
/// underline) don't throw off the others. Lines that don't fit any such
/// group are dropped rather than guessed at.
fn group_into_staves(lines: &[Line]) -> Vec<Staff> {
    let mut staves = Vec::new();
    let mut i = 0;
    while i + 5 <= lines.len() {
        if !is_staff(&lines[i..i + 5]) {
            i += 1;
            continue;
        }
        // A stray long line one space above a staff (a nearly flat beam)
        // also makes an evenly spaced five; if the five one line lower
        // fit too, keep whichever extra line is longer: staff lines run
        // the full width of the staff.
        while i + 6 <= lines.len()
            && is_staff(&lines[i + 1..i + 6])
            && lines[i + 5].length > lines[i].length
        {
            i += 1;
        }
        let group = &lines[i..i + 5];
        let mut line_ys = [0.0; 5];
        for (slot, line) in line_ys.iter_mut().zip(group) {
            *slot = line.center;
        }
        staves.push(Staff {
            line_ys,
            staff_space: (group[4].center - group[0].center) / 4.0,
            line_thickness: group.iter().map(|l| l.thickness).sum::<f64>() / 5.0,
        });
        i += 5;
    }
    staves
}

/// Five lines evenly spaced and thin compared to their spacing.
fn is_staff(group: &[Line]) -> bool {
    let gaps: Vec<f64> = group
        .windows(2)
        .map(|w| w[1].center - w[0].center)
        .collect();
    let min_gap = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let max_gap = gaps.iter().copied().fold(0.0, f64::max);
    let mean_gap = gaps.iter().sum::<f64>() / 4.0;
    let thickest = group.iter().map(|l| l.thickness).fold(0.0, f64::max);
    max_gap <= min_gap * 1.25 + 1.0 && thickest <= mean_gap * 0.5 && min_gap >= 4.0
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
    fn short_staff_on_a_wide_page_is_found() {
        let short = staff_image(120, 10, 12, 2);
        let mut page = GrayImage::from_pixel(1200, short.height(), Luma([255]));
        for y in 0..short.height() {
            for x in 0..short.width() {
                page.put_pixel(x + 30, y, *short.get_pixel(x, y));
            }
        }
        assert_eq!(detect_staves(&page).len(), 1);
    }

    #[test]
    fn evenly_spaced_thick_bars_are_not_a_staff() {
        let image = staff_image(200, 10, 12, 8);
        assert_eq!(detect_staves(&image).len(), 0);
    }

    #[test]
    fn thick_bar_lying_on_the_middle_line_does_not_hide_it() {
        let mut image = staff_image(400, 10, 12, 2);
        // A multi-bar rest's bar: 6 rows thick, centered on line 3 (y 34-35).
        for y in 32..38 {
            for x in 60..340 {
                image.put_pixel(x, y, Luma([0]));
            }
        }
        let staves = detect_staves(&image);
        assert_eq!(staves.len(), 1);
        assert!((staves[0].line_ys[2] - 34.5).abs() < 1.0);
    }

    #[test]
    fn short_line_one_space_above_does_not_shift_the_staff() {
        let mut image = staff_image(400, 30, 12, 2);
        // A flat beam, half the staff's length, one space above it.
        for y in 18..20 {
            for x in 100..300 {
                image.put_pixel(x, y, Luma([0]));
            }
        }
        let staves = detect_staves(&image);
        assert_eq!(staves.len(), 1);
        assert!((staves[0].top() - 30.5).abs() < 1.0);
    }

    #[test]
    fn blank_page_has_no_staves() {
        let image = GrayImage::from_pixel(100, 100, Luma([255]));
        assert_eq!(detect_staves(&image).len(), 0);
    }
}
