//! Page layout (PLAN.md §3 stages 4–5): staff-line removal, barlines,
//! systems, and the measure grid. Every threshold is in staff spaces, so
//! the same rules hold at any resolution.

use image::{GrayImage, Luma};
use transcribr_sanitize::{RawMeasure, RawPage, RawStaff, RawSystem};

use crate::digits::DigitTemplates;
use crate::multirest::{count_glyphs, find_bar, read_count, MultiRest};
use crate::staff::{detect_staves, Staff};

/// A barline, or a group of lines read as one (double or final barline).
/// Columns `x0..=x1`, inclusive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Barline {
    pub x0: u32,
    pub x1: u32,
}

impl Barline {
    pub fn center(&self) -> f64 {
        (self.x0 + self.x1) as f64 / 2.0
    }
}

#[derive(Debug, Clone)]
pub struct StaffLayout {
    pub staff: Staff,
    /// Horizontal extent of the staff lines.
    pub left: u32,
    pub right: u32,
    /// Measure barlines on this staff, left to right. The line at the very
    /// start of a system is not a measure boundary and is not included.
    pub barlines: Vec<Barline>,
}

/// One measure of a system, spanning columns `x0..=x1` on every staff.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureBox {
    pub x0: u32,
    pub x1: u32,
    /// The barlines bounding this measure weren't found on every staff,
    /// or the measure has no closing barline, or a multi-bar rest's count
    /// couldn't be read confidently.
    pub uncertain: bool,
    pub multi_rest: Option<MultiRest>,
}

#[derive(Debug, Clone)]
pub struct SystemLayout {
    /// Indices into [`PageLayout::staves`], top to bottom.
    pub staves: Vec<usize>,
    pub measures: Vec<MeasureBox>,
}

#[derive(Debug, Clone, Default)]
pub struct PageLayout {
    pub staves: Vec<StaffLayout>,
    pub systems: Vec<SystemLayout>,
}

impl PageLayout {
    /// What the sanitizer needs: per system, per staff, the measures.
    pub fn to_raw_page(&self) -> RawPage {
        let systems = self
            .systems
            .iter()
            .map(|system| {
                let measures: Vec<RawMeasure> = system
                    .measures
                    .iter()
                    .map(|m| RawMeasure {
                        multi_rest: m.multi_rest.as_ref().and_then(|r| r.count),
                        uncertain: m.uncertain,
                    })
                    .collect();
                RawSystem {
                    staves: system
                        .staves
                        .iter()
                        .map(|_| RawStaff {
                            measures: measures.clone(),
                        })
                        .collect(),
                }
            })
            .collect();
        RawPage { systems }
    }
}

/// Finds staves, barlines, systems and measures on a binarized page
/// (ink `0`, background `255`).
pub fn analyze_page(binary: &GrayImage) -> PageLayout {
    let staves = detect_staves(binary);
    let without_lines = remove_staff_lines(binary, &staves);

    let staves: Vec<StaffLayout> = staves
        .into_iter()
        .map(|staff| {
            let (left, right) = staff_extent(binary, &staff);
            let barlines = find_barlines(&without_lines, &staff, left, right);
            StaffLayout {
                staff,
                left,
                right,
                barlines,
            }
        })
        .collect();

    let templates = DigitTemplates::builtin();
    let systems = group_systems(binary, &staves)
        .into_iter()
        .map(|members| {
            let mut system = build_system(&staves, members);
            detect_multi_rests(binary, &without_lines, &staves, &mut system, &templates);
            system
        })
        .collect();

    PageLayout { staves, systems }
}

/// A measure is a multi-bar rest when every staff of its system shows the
/// bar (in a score, a multi-bar rest only appears when all parts rest).
/// The count is read from the first staff where it reads confidently;
/// failing that, the first readable one is kept but the measure flagged.
fn detect_multi_rests(
    binary: &GrayImage,
    clean: &GrayImage,
    staves: &[StaffLayout],
    system: &mut SystemLayout,
    templates: &DigitTemplates,
) {
    for measure in &mut system.measures {
        let bars: Vec<Option<(u32, u32)>> = system
            .staves
            .iter()
            .map(|&i| find_bar(clean, &staves[i].staff, measure.x0, measure.x1))
            .collect();
        let found = bars.iter().filter(|b| b.is_some()).count();
        if found == 0 {
            continue;
        }
        if found < bars.len() {
            measure.uncertain = true;
            continue;
        }

        let readings: Vec<MultiRest> = system
            .staves
            .iter()
            .zip(&bars)
            .filter_map(|(&i, bar)| {
                let glyphs = count_glyphs(binary, &staves[i].staff, (*bar)?);
                Some(read_count(templates, glyphs))
            })
            .collect();
        let chosen = readings
            .iter()
            .find(|r| r.confident)
            .or_else(|| readings.iter().find(|r| r.count.is_some()))
            .or_else(|| readings.first())
            .cloned();
        if let Some(reading) = chosen {
            measure.uncertain |= !reading.confident;
            measure.multi_rest = Some(reading);
        }
    }
}

fn is_ink(image: &GrayImage, x: i64, y: i64) -> bool {
    x >= 0
        && y >= 0
        && (x as u32) < image.width()
        && (y as u32) < image.height()
        && image.get_pixel(x as u32, y as u32)[0] == 0
}

/// Rows covered by staff line `line`, padded by one pixel on each side.
fn line_band(staff: &Staff, line: usize) -> (i64, i64) {
    let half = (staff.line_thickness - 1.0).max(0.0) / 2.0;
    let y0 = (staff.line_ys[line] - half).floor() as i64 - 1;
    let y1 = (staff.line_ys[line] + half).ceil() as i64 + 1;
    (y0, y1)
}

/// Erases staff-line pixels in every column where nothing crosses the
/// line (no ink directly above and below it), so symbols that sit on or
/// cross a line stay intact.
pub(crate) fn remove_staff_lines(binary: &GrayImage, staves: &[Staff]) -> GrayImage {
    let mut out = binary.clone();
    let (width, height) = binary.dimensions();
    for staff in staves {
        for line in 0..5 {
            let (y0, y1) = line_band(staff, line);
            for x in 0..width as i64 {
                if is_ink(binary, x, y0 - 1) || is_ink(binary, x, y1 + 1) {
                    continue;
                }
                for y in y0.max(0)..=y1.min(height as i64 - 1) {
                    out.put_pixel(x as u32, y as u32, Luma([255]));
                }
            }
        }
    }
    out
}

/// Left and right end of the staff lines: the longest run of columns
/// where at least four of the five lines have ink, allowing short gaps
/// (a symbol crossing a line can leave one after binarization).
fn staff_extent(binary: &GrayImage, staff: &Staff) -> (u32, u32) {
    let bands: Vec<(i64, i64)> = (0..5).map(|line| line_band(staff, line)).collect();
    let is_staff_column = |x: i64| {
        bands
            .iter()
            .filter(|&&(y0, y1)| (y0..=y1).any(|y| is_ink(binary, x, y)))
            .count()
            >= 4
    };
    let max_gap = (staff.staff_space / 2.0).max(1.0) as u32;

    let mut best: Option<(u32, u32)> = None;
    let mut run: Option<(u32, u32)> = None;
    let close = |run: (u32, u32), best: &mut Option<(u32, u32)>| {
        if best.is_none_or(|(a, b)| run.1 - run.0 > b - a) {
            *best = Some(run);
        }
    };
    for x in 0..binary.width() {
        if !is_staff_column(x as i64) {
            continue;
        }
        run = match run {
            Some((start, last)) if x - last <= max_gap + 1 => Some((start, x)),
            Some(previous) => {
                close(previous, &mut best);
                Some((x, x))
            }
            None => Some((x, x)),
        };
    }
    if let Some(run) = run {
        close(run, &mut best);
    }
    best.unwrap_or((0, binary.width().saturating_sub(1)))
}

/// Barlines are vertical strokes covering the whole staff height, thin
/// (well under a staff space), with nothing attached at their sides: a
/// stem has a notehead attached, a clef or brace is a wide shape.
fn find_barlines(clean: &GrayImage, staff: &Staff, left: u32, right: u32) -> Vec<Barline> {
    let sp = staff.staff_space;
    // Skip half a space at each end: line removal may have erased the
    // barline's pixels where it ends exactly on the top/bottom line.
    let y0 = (staff.top() + sp / 2.0).round() as i64;
    let y1 = (staff.bottom() - sp / 2.0).round() as i64;
    let rows = (y1 - y0 + 1).max(1) as f64;

    let x_from = left.saturating_sub(sp as u32);
    let x_to = (right + sp as u32).min(clean.width().saturating_sub(1));
    let mut strokes: Vec<Barline> = Vec::new();
    for x in x_from..=x_to {
        let covered = (y0..=y1).filter(|&y| is_ink(clean, x as i64, y)).count() as f64;
        if covered / rows < 0.95 {
            continue;
        }
        match strokes.last_mut() {
            Some(stroke) if stroke.x1 + 1 == x => stroke.x1 = x,
            _ => strokes.push(Barline { x0: x, x1: x }),
        }
    }
    strokes.retain(|s| (s.x1 - s.x0 + 1) as f64 <= 0.8 * sp);

    let mut groups: Vec<Barline> = Vec::new();
    for stroke in strokes {
        match groups.last_mut() {
            Some(group) if (stroke.x0 - group.x1) as f64 <= sp => group.x1 = stroke.x1,
            _ => groups.push(stroke),
        }
    }

    groups.retain(|g| !has_attached_shape(clean, staff, g));
    groups.retain(|g| g.x1 as f64 > left as f64 + sp);
    groups
}

/// Whether a dense shape touches the stroke group on either side
/// anywhere from a space above the staff to a space below it.
fn has_attached_shape(clean: &GrayImage, staff: &Staff, group: &Barline) -> bool {
    let sp = staff.staff_space;
    let window_w = (0.8 * sp).max(2.0) as i64;
    let window_h = sp.max(2.0) as i64;
    let sides = [
        (group.x0 as i64 - window_w, group.x0 as i64 - 1),
        (group.x1 as i64 + 1, group.x1 as i64 + window_w),
    ];
    let mut top = (staff.top() - sp) as i64;
    let bottom = (staff.bottom() + sp) as i64;
    while top + window_h <= bottom {
        for &(x0, x1) in &sides {
            let ink = (top..top + window_h)
                .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
                .filter(|&(x, y)| is_ink(clean, x, y))
                .count();
            if ink as f64 > 0.4 * (window_w * window_h) as f64 {
                return true;
            }
        }
        top += window_h / 2;
    }
    false
}

/// Consecutive staves belong to one system when a vertical line joins
/// them: the system-start line at their left edge, or a barline that
/// continues through the gap between them.
fn group_systems(binary: &GrayImage, staves: &[StaffLayout]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in 0..staves.len() {
        let joined = index > 0 && staves_joined(binary, &staves[index - 1], &staves[index]);
        match groups.last_mut() {
            Some(group) if joined => group.push(index),
            _ => groups.push(vec![index]),
        }
    }
    groups
}

fn staves_joined(binary: &GrayImage, upper: &StaffLayout, lower: &StaffLayout) -> bool {
    let sp = upper.staff.staff_space;
    let gap_top = (upper.staff.bottom() + sp / 2.0).round() as i64;
    let gap_bottom = (lower.staff.top() - sp / 2.0).round() as i64;
    if gap_bottom <= gap_top {
        return false;
    }
    let rows = (gap_bottom - gap_top + 1) as f64;

    let edge_from = upper.left.min(lower.left) as i64 - sp as i64;
    let edge_to = upper.left.max(lower.left) as i64 + sp as i64;
    let barline_columns = upper
        .barlines
        .iter()
        .flat_map(|b| b.x0 as i64..=b.x1 as i64);

    // Allow the line to wander a pixel either way across a tall gap: a
    // residual skew of a fraction of a degree is enough to break a
    // one-pixel-wide column.
    (edge_from..=edge_to).chain(barline_columns).any(|x| {
        let covered = (gap_top..=gap_bottom)
            .filter(|&y| (x - 1..=x + 1).any(|xx| is_ink(binary, xx, y)))
            .count() as f64;
        covered / rows >= 0.9
    })
}

/// Barlines found on a majority of the system's staves become measure
/// boundaries for all of them. A barline missing on some staves still
/// counts, but the measures on either side of it are marked uncertain.
fn build_system(staves: &[StaffLayout], members: Vec<usize>) -> SystemLayout {
    let sp = members
        .iter()
        .map(|&i| staves[i].staff.staff_space)
        .sum::<f64>()
        / members.len() as f64;
    let left = members.iter().map(|&i| staves[i].left).max().unwrap_or(0);
    let right = members.iter().map(|&i| staves[i].right).min().unwrap_or(0);

    let mut found: Vec<(Barline, usize)> = members
        .iter()
        .flat_map(|&i| staves[i].barlines.iter().map(move |&b| (b, i)))
        .collect();
    found.sort_by(|a, b| a.0.center().total_cmp(&b.0.center()));

    struct Cluster {
        bar: Barline,
        last_center: f64,
        staves: Vec<usize>,
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    for (bar, staff) in found {
        match clusters.last_mut() {
            Some(c) if bar.center() - c.last_center <= sp / 2.0 => {
                c.bar.x0 = c.bar.x0.min(bar.x0);
                c.bar.x1 = c.bar.x1.max(bar.x1);
                c.last_center = bar.center();
                if !c.staves.contains(&staff) {
                    c.staves.push(staff);
                }
            }
            _ => clusters.push(Cluster {
                bar,
                last_center: bar.center(),
                staves: vec![staff],
            }),
        }
    }
    let majority = members.len().div_ceil(2);
    let boundaries: Vec<(Barline, bool)> = clusters
        .into_iter()
        .filter(|c| c.staves.len() >= majority)
        .map(|c| (c.bar, c.staves.len() < members.len()))
        .collect();

    let mut measures = Vec::new();
    let mut start = left;
    let mut start_uncertain = false;
    for (bar, uncertain) in &boundaries {
        if bar.x0 as f64 - start as f64 >= sp {
            measures.push(MeasureBox {
                x0: start,
                x1: bar.x0,
                uncertain: start_uncertain || *uncertain,
                multi_rest: None,
            });
        }
        start = bar.x1;
        start_uncertain = *uncertain;
    }
    if right as f64 - start as f64 >= sp {
        measures.push(MeasureBox {
            x0: start,
            x1: right,
            uncertain: true,
            multi_rest: None,
        });
    }

    SystemLayout {
        staves: members,
        measures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: u32 = 12;

    struct Page {
        image: GrayImage,
    }

    impl Page {
        fn new(width: u32, height: u32) -> Self {
            Page {
                image: GrayImage::from_pixel(width, height, Luma([255])),
            }
        }

        fn fill(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.image.put_pixel(x, y, Luma([0]));
                }
            }
        }

        /// A staff from x 20 to 420 with its top line at `top`; returns
        /// the y of its bottom line.
        fn staff(&mut self, top: u32) -> u32 {
            for line in 0..5 {
                let y = top + line * SPACE;
                self.fill(20, y, 420, y + 1);
            }
            top + 4 * SPACE + 1
        }

        fn barline(&mut self, x: u32, top: u32, bottom: u32) {
            self.fill(x, top, x + 1, bottom);
        }
    }

    #[test]
    fn single_staff_measures_between_barlines() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        for x in [120, 220, 320, 419] {
            page.barline(x, 20, bottom);
        }
        let layout = analyze_page(&page.image);
        assert_eq!(layout.systems.len(), 1);
        let measures = &layout.systems[0].measures;
        assert_eq!(measures.len(), 4);
        assert!(measures.iter().all(|m| !m.uncertain));
    }

    #[test]
    fn stem_with_notehead_is_not_a_barline() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        page.barline(220, 20, bottom);
        page.barline(419, 20, bottom);
        // A chord stem spanning the staff, with a notehead attached.
        page.barline(150, 14, bottom + 6);
        page.fill(136, bottom, 149, bottom + 10);
        let layout = analyze_page(&page.image);
        assert_eq!(layout.systems[0].measures.len(), 2);
    }

    #[test]
    fn staves_joined_at_the_left_edge_form_one_system() {
        let mut page = Page::new(440, 300);
        let bottom_a = page.staff(20);
        page.staff(120);
        let bottom_c = page.staff(220);
        page.barline(20, 20, bottom_a + 100);
        for x in [220, 419] {
            for top in [20, 120] {
                page.barline(x, top, top + 4 * SPACE + 1);
            }
            page.barline(x, 220, bottom_c);
        }
        let layout = analyze_page(&page.image);
        assert_eq!(layout.staves.len(), 3);
        assert_eq!(layout.systems.len(), 2);
        assert_eq!(layout.systems[0].staves, vec![0, 1]);
        assert_eq!(layout.systems[0].measures.len(), 2);
        assert_eq!(layout.systems[1].staves, vec![2]);
    }

    #[test]
    fn barline_on_only_some_staves_is_flagged() {
        let mut page = Page::new(440, 200);
        page.staff(20);
        page.staff(120);
        page.barline(20, 20, 120 + 4 * SPACE + 1);
        page.barline(220, 20, 20 + 4 * SPACE + 1);
        for top in [20, 120] {
            page.barline(419, top, top + 4 * SPACE + 1);
        }
        let layout = analyze_page(&page.image);
        let measures = &layout.systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(measures[0].uncertain && measures[1].uncertain);
    }

    #[test]
    fn missing_final_barline_gives_an_uncertain_last_measure() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        page.barline(220, 20, bottom);
        let measures = &analyze_page(&page.image).systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(!measures[0].uncertain);
        assert!(measures[1].uncertain);
    }
}
