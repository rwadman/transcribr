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

/// The staff near a box a person drew from its `top` line to its `bottom`
/// one, between columns `x0` and `x1`: the five evenly spaced lines the
/// ink shows there. Half a space off would shift every note, and nobody
/// draws that exactly. `None` if no five lines fit.
pub fn fit_staff(binary: &GrayImage, top: f64, bottom: f64, x0: u32, x1: u32) -> Option<Staff> {
    let drawn = (bottom - top) / 4.0;
    let x1 = x1.min(binary.width().saturating_sub(1));
    if drawn < 4.0 || x1 <= x0 {
        return None;
    }
    let columns = (x1 - x0 + 1) as usize;
    // How far the lines may be from the box, and one more line beyond.
    let reach = 2.5 * drawn;
    let from = (top - reach - 1.5 * drawn).floor().max(0.0) as u32;
    let to = ((bottom + reach + 1.5 * drawn).ceil().max(0.0) as u32)
        .min(binary.height().saturating_sub(1));
    if to <= from {
        return None;
    }
    // Ink that can be a staff line's: thin, and running on sideways.
    let thin = (0.35 * drawn).max(2.0) as u32;
    let along = (0.6 * drawn).max(4.0) as usize;
    let rows: Vec<Vec<bool>> = (from..=to)
        .map(|y| {
            let mut row: Vec<bool> = (x0..=x1).map(|x| binary.get_pixel(x, y)[0] == 0).collect();
            for run in row.chunk_by_mut(|a, b| a == b) {
                if run.len() < along {
                    run.fill(false);
                }
            }
            for (x, line) in (x0..).zip(&mut row) {
                *line = *line && vertical_run(binary, x, y, thin + 1) <= thin;
            }
            row
        })
        .collect();
    let counts: Vec<usize> = rows
        .iter()
        .map(|row| row.iter().filter(|&&line| line).count())
        .collect();
    // How much of the width has a line at a row or right beside it: lines
    // on a scan are seldom quite level.
    let slack = (0.1 * drawn).round().max(1.0) as usize;
    let cover: Vec<f64> = (0..rows.len())
        .map(|i| {
            let near = &rows[i.saturating_sub(slack)..(i + slack + 1).min(rows.len())];
            let covered = (0..columns).filter(|&x| near.iter().any(|row| row[x]));
            covered.count() as f64 / columns as f64
        })
        .collect();
    let at = |y: f64| -> f64 {
        let row = (y - from as f64).round();
        if row < 0.0 {
            return 0.0;
        }
        cover.get(row as usize).copied().unwrap_or(0.0)
    };

    // Every way to put a first and a last line within reach.
    let steps = (4.0 * reach) as i64;
    let offset = |i: i64| i as f64 / 2.0 - reach;
    let mut best: Option<(f64, f64, f64)> = None;
    for first in (0..=steps).map(|i| top + offset(i)) {
        for last in (0..=steps).map(|i| bottom + offset(i)) {
            let space = (last - first) / 4.0;
            if !(0.7 * drawn..=1.4 * drawn).contains(&space) {
                continue;
            }
            let lines = [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| at(first + i * space));
            let least = lines.iter().copied().fold(f64::INFINITY, f64::min);
            let sum: f64 = lines.iter().sum();
            if least < 0.25 || sum < 2.0 {
                continue;
            }
            // Four of a staff's lines and a ledger line or a beam also make
            // five: a staff has nothing going on beyond its own. Else the
            // nearest to what was drawn.
            let beyond = at(first - space) + at(last + space);
            let moved = ((first + last) - (top + bottom)).abs() / 2.0 / drawn;
            let score = sum + 2.0 * least - beyond - 0.15 * moved;
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, first, space));
            }
        }
    }
    let (_, first, space) = best?;

    // Each line where its own ink is.
    let mut line_ys = [0.0; 5];
    let mut thickness = 0.0;
    for (i, line) in line_ys.iter_mut().enumerate() {
        let y = first + i as f64 * space - from as f64;
        let near = (y - 0.25 * space).round().max(0.0) as usize
            ..((y + 0.25 * space).round().max(0.0) as usize + 1).min(rows.len());
        let most = near.clone().map(|row| counts[row]).max().unwrap_or(0);
        let own = near.filter(|&row| counts[row] * 2 >= most.max(1));
        let (mut weight, mut sum) = (0.0, 0.0);
        for row in own {
            weight += counts[row] as f64;
            sum += counts[row] as f64 * row as f64;
        }
        if weight == 0.0 {
            return None;
        }
        *line = from as f64 + sum / weight;
        thickness += weight / most as f64 / 5.0;
    }
    Some(Staff {
        line_ys,
        staff_space: (line_ys[4] - line_ys[0]) / 4.0,
        line_thickness: thickness.max(1.0),
    })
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

    fn draw(image: &mut GrayImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) {
        for y in y {
            for x in x.clone() {
                image.put_pixel(x, y, Luma([0]));
            }
        }
    }

    #[test]
    fn a_drawn_box_is_fitted_to_the_lines() {
        let mut image = GrayImage::from_pixel(500, 260, Luma([255]));
        for line in 0..5 {
            draw(&mut image, 20..480, 100 + 12 * line..102 + 12 * line);
        }
        // A flat beam a space above, and stems with heads.
        draw(&mut image, 100..260, 86..91);
        for x in [100, 180, 258] {
            draw(&mut image, x..x + 2, 86..130);
            draw(&mut image, x - 12..x, 125..135);
        }
        let lines = [100.5, 112.5, 124.5, 136.5, 148.5];
        // Drawn exactly, half a space or two spaces off, too tall, too flat.
        for (top, bottom) in [
            (100.0, 149.0),
            (106.0, 155.0),
            (94.0, 143.0),
            (124.0, 173.0),
            (76.0, 125.0),
            (92.0, 157.0),
            (106.0, 144.0),
        ] {
            let staff = fit_staff(&image, top, bottom, 0, 499).unwrap();
            for (fitted, line) in staff.line_ys.iter().zip(lines) {
                assert!((fitted - line).abs() < 0.3, "{top}-{bottom}: {staff:?}");
            }
            assert!((staff.staff_space - 12.0).abs() < 0.1);
            assert!((staff.line_thickness - 2.0).abs() < 0.3);
        }
        // Nothing there.
        assert_eq!(fit_staff(&image, 200.0, 248.0, 0, 499), None);
        assert_eq!(fit_staff(&image, 100.0, 101.0, 0, 499), None);
        assert_eq!(fit_staff(&image, 300.0, 350.0, 0, 499), None);
        assert_eq!(fit_staff(&image, 100.0, 149.0, 700, 900), None);
    }

    #[test]
    fn a_staff_that_slopes_a_little_is_fitted_in_the_middle() {
        let mut image = GrayImage::from_pixel(600, 160, Luma([255]));
        for x in 0..600 {
            for line in 0..5 {
                let y = 50 + 16 * line + x / 200;
                draw(&mut image, x..x + 1, y..y + 2);
            }
        }
        let staff = fit_staff(&image, 44.0, 109.0, 0, 599).unwrap();
        assert!((staff.top() - 51.5).abs() < 1.0, "{staff:?}");
        assert!((staff.staff_space - 16.0).abs() < 0.2);
    }

    #[test]
    fn blank_page_has_no_staves() {
        let image = GrayImage::from_pixel(100, 100, Luma([255]));
        assert_eq!(detect_staves(&image).len(), 0);
    }
}
