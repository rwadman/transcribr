//! Staves that are visible on a page, for pointing out those on no line
//! read. Recognition follows each staff line along a row of pixels, which a
//! tilted, curved or broken line isn't on. Here each narrow strip of the page
//! is looked at by itself, and five lines are a staff if they go on from
//! strip to strip. What this finds is only shown to a person, who has it
//! read or not, so it would rather miss a staff than take a table for one.

use image::GrayImage;
use serde::Serialize;
use transcribr_input::preprocess::{binarize_sauvola, denoise};
use transcribr_omr::middle;

/// A staff seen on a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SeenStaff {
    /// Its first and last column.
    pub x0: u32,
    pub x1: u32,
    /// Its top and bottom line, halfway along it.
    pub y0: u32,
    pub y1: u32,
    /// A line at their start or end joins it to the staff before it in the
    /// list: they are played together.
    pub joined: bool,
}

/// How many strips a page is divided into.
const STRIPS: u32 = 48;

/// How much of a staff has something between its lines, if there is music on it:
/// a clef alone is more.
const WRITTEN: f64 = 0.01;

/// How much of a strip's columns a staff line has ink in.
const COVER: f64 = 0.6;

/// The staves on `page` (straightened, as for [`reread()`](crate::reread())),
/// from the top.
pub fn staves_seen(page: &GrayImage) -> Vec<SeenStaff> {
    if page.width() < 4 * STRIPS || page.height() < 40 {
        return Vec::new();
    }
    let ink = denoise(&binarize_sauvola(page, 25, 0.2));
    let strips = lines_in_strips(&ink);
    let mut staves: Vec<Traced> = trace(&strips, page.width() / 40)
        .into_iter()
        .filter(|t| t.is_staff(&strips, page.width()))
        .collect();
    // The surest first: where two overlap, as with a staff of which four lines
    // and a ledger line were taken for another, that one is right.
    staves.sort_by_key(|t| std::cmp::Reverse(t.fives.iter().filter(|f| f.whole).count()));
    let mut kept: Vec<Traced> = Vec::new();
    for staff in staves {
        if !kept.iter().any(|k| k.touches(&staff)) {
            kept.push(staff);
        }
    }
    // Staves on a page are much the same size; five rules of a form aren't
    // that size as well.
    let mut spaces: Vec<u32> = kept.iter().map(|t| (4.0 * t.space()) as u32).collect();
    if let Some(usual) = middle(&mut spaces) {
        let usual = usual as f64 / 4.0;
        kept.retain(|t| (0.6..=1.5).contains(&(t.space() / usual)));
    }
    kept.sort_by(|a, b| a.middle().total_cmp(&b.middle()));

    kept.retain(|t| t.is_written_on(&ink, t.ends(&ink)));
    let ends: Vec<(u32, u32)> = kept.iter().map(|t| t.ends(&ink)).collect();
    // Those of a system after each other, though one beside it may come between.
    let mut systems: Vec<Vec<usize>> = Vec::new();
    for i in 0..kept.len() {
        let over = |k: &usize| ends[*k].0 < ends[i].1 && ends[i].0 < ends[*k].1;
        let above = (0..i).rev().find(over);
        let above = above.filter(|&k| joined(&ink, (&kept[k], ends[k]), (&kept[i], ends[i])));
        match systems.iter_mut().find(|s| s.last() == above.as_ref()) {
            Some(system) => system.push(i),
            None => systems.push(vec![i]),
        }
    }
    let in_order = systems
        .iter()
        .flat_map(|s| s.iter().enumerate().map(|(k, &i)| (i, k > 0)));
    in_order
        .map(|(i, joined)| {
            let (staff, (x0, x1)) = (&kept[i], ends[i]);
            let (center, half) = (staff.at((x0 + x1) as f64 / 2.0), 2.0 * staff.space());
            SeenStaff {
                x0,
                x1,
                y0: (center - half).round().max(0.0) as u32,
                y1: (center + half).round().max(0.0) as u32,
                joined,
            }
        })
        .collect()
}

/// A strip of the page: the rows with a line across most of it.
struct Strip {
    /// Its columns, the last left out.
    x0: u32,
    x1: u32,
    lines: Vec<f64>,
}

/// The thin lines across each strip of a page.
fn lines_in_strips(ink: &GrayImage) -> Vec<Strip> {
    let (width, height) = ink.dimensions();
    // Vertical runs of ink, by column. Staff lines are by far the most common
    // ones on a page of music.
    let mut columns: Vec<Vec<(u32, u32)>> = vec![Vec::new(); width as usize];
    for (y, row) in ink.rows().enumerate() {
        let y = y as u32;
        for (pixel, runs) in row.zip(&mut columns) {
            if pixel[0] != 0 {
                continue;
            }
            match runs.last_mut() {
                Some(run) if run.1 + 1 == y => run.1 = y,
                _ => runs.push((y, y)),
            }
        }
    }
    let mut lengths = vec![0u32; height as usize + 1];
    for (a, b) in columns.iter().flatten() {
        lengths[(b - a + 1) as usize] += 1;
    }
    let most = (1..lengths.len()).max_by_key(|&n| lengths[n]).unwrap_or(1) as u32;
    let thin = 2 * most + 1;

    let edge = |i: u32| (i as u64 * width as u64 / STRIPS as u64) as u32;
    let mut starts = vec![0i32; height as usize + 3];
    (0..STRIPS)
        .map(|i| {
            let (x0, x1) = (edge(i), edge(i + 1));
            // How many columns have a thin line at each row or right beside
            // it: how rows `y - 1` and `y` differ in that, first.
            starts.fill(0);
            let runs = columns[x0 as usize..x1 as usize].iter().flatten();
            for &(a, b) in runs.filter(|(a, b)| b - a < thin) {
                starts[a as usize] += 1;
                starts[b as usize + 3] -= 1;
            }
            // Row `y` is at `y + 1` there.
            let least = (COVER * (x1 - x0) as f64) as i32;
            let mut lines = Vec::new();
            let (mut count, mut sum, mut weight, mut rows) = (0, 0.0, 0.0, 0);
            for (row, by) in starts.iter().enumerate() {
                count += by;
                if count >= least {
                    sum += count as f64 * (row as f64 - 1.0);
                    weight += count as f64;
                    rows += 1;
                } else if rows > 0 {
                    // Anything thicker is no line, but shading.
                    if rows <= 2 * thin + 2 {
                        lines.push(sum / weight);
                    }
                    (sum, weight, rows) = (0.0, 0.0, 0);
                }
            }
            Strip { x0, x1, lines }
        })
        .collect()
}

/// Five evenly spaced lines in a strip.
#[derive(Clone, Copy, Debug)]
struct Five {
    strip: usize,
    /// The middle line.
    y: f64,
    space: f64,
    /// A sixth line follows them, above or below.
    more: (bool, bool),
    /// All five are there, not only most of them.
    whole: bool,
}

impl Strip {
    /// The line nearest row `y`, if it is at most `off` from it.
    fn near(&self, y: f64, off: f64) -> Option<f64> {
        let lines = self.lines.iter().copied();
        let nearest = lines.min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()));
        nearest.filter(|line| (line - y).abs() <= off)
    }

    /// Whether there is a sixth line above or below the five around row `y`.
    fn more(&self, y: f64, space: f64) -> (bool, bool) {
        let there = |y: f64| self.near(y, 0.15 * space + 1.0).is_some();
        (there(y - 3.0 * space), there(y + 3.0 * space))
    }

    /// The five lines of which the middle one is expected at row `y`, if at
    /// least three are there: notes and beams hide the others.
    fn most_of_five(&self, index: usize, y: f64, space: f64) -> Option<Five> {
        let off = |k: i32| {
            let at = y + k as f64 * space;
            self.near(at, 0.2 * space + 1.0).map(|line| line - at)
        };
        let seen: Vec<f64> = (-2..=2).filter_map(off).collect();
        let y = y + seen.iter().sum::<f64>() / seen.len().max(1) as f64;
        (seen.len() >= 3).then(|| Five {
            strip: index,
            y,
            space,
            more: self.more(y, space),
            whole: false,
        })
    }
}

/// Every five evenly spaced lines in strip `index`, at most `widest` apart.
fn fives(index: usize, strip: &Strip, widest: u32) -> Vec<Five> {
    let lines = &strip.lines;
    let near = |y: f64, off: f64| strip.near(y, off);
    let mut found = Vec::new();
    for (i, &first) in lines.iter().enumerate() {
        for &second in &lines[i + 1..] {
            let mut space = second - first;
            if space > widest as f64 {
                break;
            }
            if space < 5.0 {
                continue;
            }
            let mut last = second;
            let mut count = 2;
            while let Some(next) = near(last + space, 0.12 * space + 1.0).filter(|_| count < 5) {
                last = next;
                count += 1;
                space = (last - first) / (count - 1) as f64;
            }
            // Lines between them as well: that is some other pattern.
            let between = |k: usize| near(first + (k as f64 + 0.5) * space, 0.2 * space);
            if count < 5 || (0..4).filter_map(between).count() > 1 {
                continue;
            }
            let y = first + 2.0 * space;
            found.push(Five {
                strip: index,
                y,
                space,
                more: strip.more(y, space),
                whole: true,
            });
        }
    }
    found
}

/// Five lines followed from strip to strip.
#[derive(Clone, Debug)]
struct Traced {
    fives: Vec<Five>,
    strip: f64,
}

/// Follows every five lines across the page.
fn trace(strips: &[Strip], widest: u32) -> Vec<Traced> {
    /// Notes, or something whited out, can hide the lines for this many
    /// strips.
    const GAP: usize = 6;
    let width = strips.first().map_or(1, |s| s.x1 - s.x0) as f64;
    let mut traced: Vec<Traced> = Vec::new();
    for (index, strip) in strips.iter().enumerate() {
        let mut taken = vec![false; traced.len()];
        for five in fives(index, strip, widest) {
            let next = traced
                .iter()
                .enumerate()
                .filter(|&(i, t)| !taken[i] && index - t.last().strip <= GAP)
                .map(|(i, t)| (i, (t.expected(index) - five.y).abs(), t.last().space))
                .filter(|&(_, off, space)| {
                    off <= 0.4 * space && (five.space - space).abs() <= 0.15 * space + 0.5
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match next {
                Some((i, ..)) => {
                    traced[i].fives.push(five);
                    taken[i] = true;
                }
                None => {
                    traced.push(Traced {
                        fives: vec![five],
                        strip: width,
                    });
                    taken.push(true);
                }
            }
        }
        for (traced, _) in traced.iter_mut().zip(taken).filter(|(_, taken)| !taken) {
            if index - traced.last().strip <= GAP {
                let (y, space) = (traced.expected(index), traced.last().space);
                traced.fives.extend(strip.most_of_five(index, y, space));
            }
        }
    }
    traced
}

impl Traced {
    fn last(&self) -> &Five {
        self.fives.last().expect("it has the one it began with")
    }

    /// The row of its middle line in strip `index`, after its last one: going
    /// on as it did over the strips before.
    fn expected(&self, index: usize) -> f64 {
        let last = self.last();
        let before = &self.fives[self.fives.len().saturating_sub(6)];
        let strips = last.strip - before.strip;
        if strips < 3 {
            return last.y;
        }
        let slope = (last.y - before.y) / strips as f64;
        last.y + slope * (index - last.strip) as f64
    }

    /// The row of its middle line at column `x`.
    fn at(&self, x: f64) -> f64 {
        let strip = x / self.strip - 0.5;
        let after = self.fives.iter().position(|f| f.strip as f64 >= strip);
        let (a, b) = match after {
            Some(0) => return self.fives[0].y,
            None => return self.last().y,
            Some(i) => (&self.fives[i - 1], &self.fives[i]),
        };
        let part = (strip - a.strip as f64) / (b.strip - a.strip) as f64;
        a.y + part * (b.y - a.y)
    }

    fn space(&self) -> f64 {
        let sum: f64 = self.fives.iter().map(|f| f.space).sum();
        sum / self.fives.len() as f64
    }

    fn middle(&self) -> f64 {
        let sum: f64 = self.fives.iter().map(|f| f.y).sum();
        sum / self.fives.len() as f64
    }

    /// Whether it is long and unbroken enough for a staff, and no part of
    /// more lines, as in a table or tablature.
    fn is_staff(&self, strips: &[Strip], width: u32) -> bool {
        let (first, last) = (self.fives[0].strip, self.last().strip);
        let long = (strips[last].x1 - strips[first].x0) as f64;
        let count = self.fives.len() as f64;
        let whole = self.fives.iter().filter(|f| f.whole).count() as f64;
        let above = self.fives.iter().filter(|f| f.more.0).count() as f64;
        let below = self.fives.iter().filter(|f| f.more.1).count() as f64;
        long >= (0.15 * width as f64).max(12.0 * self.space())
            && count >= 0.6 * (last - first + 1) as f64
            && whole >= 0.25 * count
            && above.max(below) <= 0.3 * count
    }

    /// Whether they are in each other's way.
    fn touches(&self, other: &Traced) -> bool {
        let (a, b) = (self.fives[0].strip, self.last().strip);
        let (c, d) = (other.fives[0].strip, other.last().strip);
        let x = (a.max(c) as f64 + b.min(d) as f64 + 1.0) / 2.0 * self.strip;
        a <= d && c <= b && (self.at(x) - other.at(x)).abs() < 2.0 * (self.space() + other.space())
    }

    /// How many of the spaces between its lines have ink in the middle at
    /// column `x`.
    fn between(&self, ink: &GrayImage, x: i64) -> usize {
        let y = self.at(x as f64 + 0.5);
        let inked = |k: &f64| is_ink(ink, x, y + k * self.space(), 0);
        [-1.5, -0.5, 0.5, 1.5].iter().filter(|k| inked(k)).count()
    }

    /// Whether anything is written on it, between its ends: music paper has
    /// staves left over.
    fn is_written_on(&self, ink: &GrayImage, (x0, x1): (u32, u32)) -> bool {
        let edge = 2 * self.space() as i64;
        let columns = x0 as i64 + edge..x1 as i64 - edge;
        let all = columns.clone().count() as f64;
        let inked = columns.filter(|&x| self.between(ink, x) > 0).count() as f64;
        inked > WRITTEN * all
    }

    /// Its first and last column: as far as three of its lines go on, but not
    /// far beyond where all five were seen, into the dark edge of a scan.
    fn ends(&self, ink: &GrayImage) -> (u32, u32) {
        let space = self.space();
        let on_lines = |x: i64| {
            let y = self.at(x as f64 + 0.5);
            let on = |k: &i32| is_ink(ink, x, y + *k as f64 * space, 1);
            (-2..=2).filter(on).count() >= 3
        };
        let furthest = (8.0 * self.strip) as i64;
        let follow = |from: i64, dir: i64| {
            let mut end = from;
            let mut x = from;
            while (0..ink.width() as i64).contains(&x)
                && (x - end).abs() <= space as i64
                && (x - from).abs() <= furthest
            {
                if on_lines(x) {
                    end = x;
                }
                x += dir;
            }
            end as u32
        };
        // From within the strip, which it may not fill.
        let inside = |five: Option<&Five>| {
            let strip = five.unwrap_or(self.last()).strip;
            ((strip as f64 + 0.5) * self.strip) as i64
        };
        let mut whole = self.fives.iter().filter(|f| f.whole);
        let first = whole.next();
        let last = whole.next_back().or(first);
        (follow(inside(first), -1), follow(inside(last), 1))
    }
}

/// Whether there is ink at column `x` and row `y`, or up to `off` rows from it.
fn is_ink(ink: &GrayImage, x: i64, y: f64, off: i64) -> bool {
    let y = y.round() as i64;
    (y - off..=y + off).any(|y| {
        (0..ink.width() as i64).contains(&x)
            && (0..ink.height() as i64).contains(&y)
            && ink.get_pixel(x as u32, y as u32)[0] == 0
    })
}

/// Whether a line down the page joins two staves where both start or end: the
/// one starting a system, or a barline through all its staves.
fn joined(
    ink: &GrayImage,
    (upper, (a, b)): (&Traced, (u32, u32)),
    (lower, (c, d)): (&Traced, (u32, u32)),
) -> bool {
    let space = upper.space();
    let near = |one: u32, other: u32| (one as f64 - other as f64).abs() <= 2.0 * space;
    let line_at = |x: i64| {
        let top = upper.at(x as f64) + 2.5 * space;
        let bottom = lower.at(x as f64) - 2.5 * space;
        let rows = (bottom - top) as i64;
        if rows < 2 {
            return false;
        }
        // On a tilted page it isn't quite upright: followed down, it may
        // move sideways by a pixel now and then.
        let mut at = x;
        let inked = (0..rows).filter(|row| {
            let here = [0, -1, 1].map(|by| at + by);
            let next = here
                .into_iter()
                .find(|&x| is_ink(ink, x, top + *row as f64, 0));
            at = next.unwrap_or(at);
            next.is_some()
        });
        inked.count() as f64 >= 0.9 * rows as f64
    };
    let around = |one: u32, other: u32| {
        let off = space as i64;
        near(one, other) && (one.min(other) as i64 - off..=one.max(other) as i64 + off).any(line_at)
    };
    around(a, c) || around(b, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    /// A photo of a page: grey, and darker to the right.
    fn page() -> GrayImage {
        GrayImage::from_fn(1200, 900, |x, _| Luma([230 - (x / 12) as u8]))
    }

    fn dot(page: &mut GrayImage, x: u32, y: f64) {
        let shade = page.get_pixel(x, y as u32)[0] / 4;
        page.put_pixel(x, y as u32, Luma([shade]));
    }

    /// `count` lines from `x0` to `x1`, `space` apart: the first one at the
    /// row `top` gives for each column.
    fn lines(
        page: &mut GrayImage,
        (x0, x1): (u32, u32),
        top: &dyn Fn(f64) -> f64,
        count: u32,
        space: f64,
    ) {
        for x in x0..x1 {
            for k in 0..count {
                let y = top(x as f64) + k as f64 * space;
                dot(page, x, y);
                dot(page, x, y + 1.0);
            }
        }
    }

    /// Stems with heads on a staff, every `apart` columns.
    fn notes(page: &mut GrayImage, (x0, x1): (u32, u32), top: &dyn Fn(f64) -> f64, apart: usize) {
        for x in (x0 + 30..x1 - 30).step_by(apart) {
            for dy in 0..40 {
                dot(page, x + 13, top(x as f64) - 4.0 + dy as f64);
            }
            for (dx, dy) in (0..14).flat_map(|dx| (0..11).map(move |dy| (dx, dy))) {
                dot(page, x + dx, top(x as f64) + 31.0 + dy as f64);
            }
        }
    }

    fn staff(page: &mut GrayImage, x: (u32, u32), top: &dyn Fn(f64) -> f64) {
        lines(page, x, top, 5, 12.0);
        notes(page, x, top, 70);
    }

    /// The tops of the staves seen, to within a few rows.
    fn tops(page: &GrayImage) -> Vec<u32> {
        staves_seen(page)
            .iter()
            .map(|s| (s.y0 + 5) / 10 * 10)
            .collect()
    }

    #[test]
    fn a_staff_that_slopes_and_bends_is_seen() {
        let mut page = page();
        staff(&mut page, (100, 1100), &|_| 100.0);
        // Up by 25 rows over the page, and one curved like a book's.
        staff(&mut page, (100, 1100), &|x| 312.0 - x / 40.0);
        staff(&mut page, (100, 1100), &|x| {
            500.0 + ((x - 600.0) / 130.0).powi(2)
        });
        let staves = staves_seen(&page);
        assert_eq!(staves.len(), 3, "{staves:?}");
        for s in &staves {
            assert!(s.x0.abs_diff(100) <= 2 && s.x1.abs_diff(1099) <= 2, "{s:?}");
            assert!((s.y1 - s.y0).abs_diff(48) <= 2 && !s.joined, "{s:?}");
        }
        assert!(staves[1].y0.abs_diff(297) <= 2, "{staves:?}");
        // Along a row of pixels, not all of their lines go on.
        let ink = denoise(&binarize_sauvola(&page, 25, 0.2));
        assert!(transcribr_omr::detect_staves(&ink).len() < 3);
    }

    #[test]
    fn notes_close_together_dont_hide_a_staff() {
        let mut page = page();
        lines(&mut page, (100, 1100), &|_| 100.0, 5, 12.0);
        notes(&mut page, (100, 700), &|_| 100.0, 28);
        assert_eq!(tops(&page), [100]);
    }

    #[test]
    fn other_lines_are_no_staves() {
        // A table, tablature, four lines, and rules too far apart.
        for (count, space) in [(9, 12.0), (6, 14.0), (4, 12.0), (5, 60.0)] {
            let mut page = page();
            lines(&mut page, (100, 1100), &|_| 100.0, count, space);
            notes(&mut page, (100, 1100), &|_| 100.0, 70);
            assert_eq!(tops(&page), [0; 0], "{count} lines {space} apart");
        }
        // Lines of text, a beamed run, and a box around a title.
        let mut page = page();
        for row in 0..5 {
            for x in (100..1100).filter(|x| x % 9 < 5) {
                (0..8).for_each(|dy| dot(&mut page, x, 100.0 + 12.0 * row as f64 + dy as f64));
            }
        }
        for x in 300..400 {
            for k in 0..5 {
                (0..6).for_each(|dy| dot(&mut page, x, 300.0 + 12.0 * k as f64 + dy as f64));
            }
        }
        lines(&mut page, (400, 800), &|_| 500.0, 2, 60.0);
        assert_eq!(tops(&page), [0; 0]);
    }

    #[test]
    fn an_empty_staff_is_not_music() {
        let mut page = page();
        lines(&mut page, (100, 1100), &|_| 100.0, 5, 12.0);
        staff(&mut page, (100, 1100), &|_| 300.0);
        assert_eq!(tops(&page), [300]);
    }

    #[test]
    fn a_form_ruled_wider_than_the_staves_is_left_out() {
        let mut page = page();
        for y in [100.0, 250.0, 400.0] {
            staff(&mut page, (100, 1100), &|_| y);
        }
        lines(&mut page, (100, 1100), &|_| 600.0, 5, 25.0);
        notes(&mut page, (100, 1100), &|_| 600.0, 70);
        assert_eq!(tops(&page), [100, 250, 400]);
    }

    #[test]
    fn staves_of_a_system_are_joined_also_with_another_beside_it() {
        let mut page = page();
        let slope = |x: f64| x / 100.0;
        for y in [100.0, 200.0, 500.0] {
            staff(&mut page, (100, 640), &|x| y + slope(x));
        }
        // A coda set apart, on nearly the same rows.
        for y in [96.0, 196.0] {
            staff(&mut page, (850, 1150), &|x| y + slope(x));
        }
        for x in [100, 101, 850, 851] {
            let top = if x < 200 { 100.0 } else { 96.0 } + slope(x as f64);
            (0..148).for_each(|dy| dot(&mut page, x, top + dy as f64));
        }
        let staves = staves_seen(&page);
        let seen: Vec<_> = staves
            .iter()
            .map(|s| (s.x0 / 100, s.y0 / 100, s.joined))
            .collect();
        assert_eq!(
            seen,
            [
                (1, 1, false),
                (1, 2, true),
                (8, 1, false),
                (8, 2, true),
                (1, 5, false)
            ]
        );
    }
}
