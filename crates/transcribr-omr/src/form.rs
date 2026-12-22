//! What a scan prints over a system about the form of the piece besides
//! its barlines: numbered endings, and segno and coda signs. The learned
//! detector says about where an ending's bracket is, but not where it
//! ends or whether it is hooked down there, so the bracket is followed in
//! the ink. (Jumps in words, such as "D.S. al Coda", are read with the
//! other text, in `text`.)

use image::GrayImage;

use crate::layout::{MeasureBox, StaffLayout, SystemLayout};
use crate::learned::Found;
use crate::text::to_before;

/// An ending's bracket: its line from `x0` to `x1` at height `y`, and
/// whether it is hooked down at either end.
#[derive(Clone, Debug, PartialEq)]
struct Bracket {
    x0: f64,
    x1: f64,
    y: f64,
    hook_left: bool,
    hook_right: bool,
    /// What is printed inside its start, if something was found there:
    /// what it says, or nothing if that can't be read.
    label: Option<String>,
}

/// Puts the endings and signs among `found` in the structure of the
/// measures of a page's `systems`, from top to bottom. `clean` is the page
/// without its staff lines, ink `0`.
pub(crate) fn place(
    clean: &GrayImage,
    staves: &[StaffLayout],
    systems: &mut [SystemLayout],
    found: &[Found],
) {
    // Each system's symbols: those over its top staff, under the system
    // before.
    let mut over: Vec<Vec<&Found>> = Vec::new();
    let mut above = f64::NEG_INFINITY;
    for system in systems.iter() {
        let (Some(&first), Some(&last)) = (system.staves.first(), system.staves.last()) else {
            over.push(Vec::new());
            continue;
        };
        let staff = &staves[first].staff;
        let from = above.max(staff.top() - 12.0 * staff.staff_space);
        let here = |f: &&Found| f.y() > from && f.y() < staff.top();
        over.push(found.iter().filter(here).collect());
        above = staves[last].staff.bottom();
    }
    place_signs(systems, &over, found);

    let brackets: Vec<Vec<Bracket>> = systems
        .iter()
        .zip(&over)
        .map(|(system, over)| match system.staves.first() {
            Some(&first) => brackets(clean, &staves[first], over),
            None => Vec::new(),
        })
        .collect();
    let space = |system: &SystemLayout| {
        let first = system.staves.first();
        first.map_or(1.0, |&i| staves[i].staff.staff_space)
    };
    // The ending that goes on from the system before, and the last number
    // of the ending that the bar before closed.
    let mut open: Option<String> = None;
    let mut closed: Option<u32> = None;
    for k in 0..systems.len() {
        let sp = space(&systems[k]);
        let goes_on = brackets
            .get(k + 1)
            .and_then(|b| b.first())
            .is_some_and(|b| {
                let next = &systems[k + 1];
                !b.starts() && next.measures.first().is_some_and(|m| b.x0 < m.x1 as f64)
            });
        let measures = &mut systems[k].measures;
        let mut done = 0;
        for bracket in &brackets[k] {
            let Some(first) = measure_at(measures, bracket.x0 + sp) else {
                continue;
            };
            let numbers = if bracket.starts() {
                if first > done {
                    closed = None; // Not right after the ending before.
                }
                let label = bracket.label.as_deref().unwrap_or_default();
                // Words ("On cue") are for an ending after a numbered one,
                // though that can be on the page before.
                let words = label.chars().filter(|c| c.is_alphabetic()).count() >= 3;
                let first_number = if words { 2 } else { 1 };
                let numbers = ending_numbers(label, closed.map_or(first_number, |n| n + 1));
                measures[first].structure.ending_start = Some(numbers.clone());
                numbers
            } else if let Some(numbers) = open.take() {
                numbers
            } else {
                continue;
            };
            // It ends with the last bar that starts well before its end: an
            // open one can stop short of its last barline, or run past it.
            let last = measures
                .iter()
                .rposition(|m| (m.x0 as f64) < bracket.x1 - sp)
                .map_or(first, |i| i.max(first));
            closed = numbers.rsplit(", ").next().and_then(|n| n.parse().ok());
            done = last + 1;
            if last + 1 == measures.len() && !bracket.hook_right && goes_on {
                open = Some(numbers);
            } else {
                measures[last].structure.ending_stop = Some((numbers, bracket.hook_right));
            }
        }
        if done < measures.len() {
            closed = None;
        }
    }
}

/// Segno and coda signs, over the bar they mark. A coda sign after "To"
/// is a jump to the coda; so is one followed by another later on the page.
fn place_signs(systems: &mut [SystemLayout], over: &[Vec<&Found>], found: &[Found]) {
    let is_coda = |f: &&&Found| f.class == "coda";
    let mut codas = over.iter().flatten().filter(is_coda).count();
    let named = found
        .iter()
        .any(|f| f.class == "coda" && to_before(f, found).is_some());
    for (system, over) in systems.iter_mut().zip(over) {
        let mut signs: Vec<&&Found> = over
            .iter()
            .filter(|f| f.class == "segno" || is_coda(f))
            .collect();
        signs.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        for sign in signs {
            // A jump is where its words start: it can run on past its bar.
            let to = to_before(sign, found).filter(|_| sign.class == "coda");
            let x = to.map_or(sign.x(), |to| to.x0);
            let Some(i) = measure_at(&system.measures, x) else {
                continue;
            };
            let structure = &mut system.measures[i].structure;
            if sign.class == "segno" {
                structure.segno = true;
                continue;
            }
            codas -= 1;
            if to.is_some() || (codas > 0 && !named) {
                structure.jumps.push("To Coda".into());
            } else {
                structure.coda = true;
            }
        }
    }
}

/// The measure column `x` is in; the first or last for one outside them.
fn measure_at(measures: &[MeasureBox], x: f64) -> Option<usize> {
    let after = measures.iter().position(|m| x < m.x1 as f64);
    after.or(measures.len().checked_sub(1))
}

/// The numbers of an ending labelled `label`, comma-separated. One that
/// can't be read, or that isn't a number ("On cue"), is the `expected`:
/// the number after that of the ending before it.
fn ending_numbers(label: &str, expected: u32) -> String {
    let mut numbers: Vec<u32> = Vec::new();
    let starts = label.trim_start().starts_with(|c: char| c.is_ascii_digit());
    for run in label
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| starts && !s.is_empty())
    {
        // The bracket's hook can be read as a digit before the number's
        // own ("12." for "2."): nothing has ten endings.
        let digits: Vec<u32> = run.chars().filter_map(|c| c.to_digit(10)).collect();
        let n = match digits.as_slice() {
            [n] => *n,
            many if many.contains(&expected) => expected,
            [.., n] => *n,
            [] => continue,
        };
        // They go up; anything else is misread.
        if n > 0 && numbers.last().is_none_or(|&last| n > last) {
            numbers.push(n);
        }
    }
    match numbers.as_slice() {
        [] => numbers.push(expected),
        // "2.3..": the first of several wasn't read.
        &[first, _, ..] if first > expected => {
            numbers.splice(..0, expected..first);
        }
        _ => {}
    }
    let text: Vec<String> = numbers.iter().map(u32::to_string).collect();
    text.join(", ")
}

impl Bracket {
    /// Whether an ending starts here, rather than going on from the system
    /// before.
    fn starts(&self) -> bool {
        self.hook_left || self.label.is_some()
    }
}

/// The endings' brackets over a system, left to right: `over` is what
/// was found over its top staff, `layout`.
fn brackets(clean: &GrayImage, layout: &StaffLayout, over: &[&Found]) -> Vec<Bracket> {
    let staff = &layout.staff;
    let sp = staff.staff_space;
    // The detector has one class for brackets and for what they say: its
    // boxes are of either.
    let boxes: Vec<&&Found> = over.iter().filter(|f| f.class == "volta").collect();
    let mut lines: Vec<Bracket> = Vec::new();
    for f in &boxes {
        let rows = (
            (f.y0 - 1.4 * sp).max(0.0) as i64,
            (f.y0 + 0.9 * sp).min(staff.top() - 0.5 * sp) as i64,
        );
        let mut longest: Option<Bracket> = None;
        let mut x = f.x0;
        while x <= f.x1 {
            for y in rows.0..=rows.1 {
                // Each line once: at its top edge.
                if !is_ink(clean, x as i64, y) || is_ink(clean, x as i64, y - 1) {
                    continue;
                }
                let Some(line) = follow_line(clean, x as i64, y, sp) else {
                    continue;
                };
                let length = |b: &Bracket| b.x1 - b.x0;
                if length(&line) >= 2.5 * sp
                    && longest.as_ref().is_none_or(|l| length(&line) > length(l))
                {
                    longest = Some(line);
                }
            }
            x += 0.7 * sp;
        }
        if let Some(line) = longest {
            let same =
                |l: &Bracket| (l.y - line.y).abs() < 0.8 * sp && l.x0 < line.x1 && line.x0 < l.x1;
            if !lines.iter().any(same) {
                lines.push(line);
            }
        }
    }
    lines.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    lines.retain(|l| !framed(clean, l, staff.top(), sp));
    // A break in the ink isn't the end of a bracket: that has a hook, or
    // the next one's beside it.
    let mut joined: Vec<Bracket> = Vec::new();
    for line in lines {
        match joined.last_mut() {
            Some(l)
                if !l.hook_right
                    && !line.hook_left
                    && line.x0 - l.x1 < 2.0 * sp
                    && (line.y - l.y).abs() < 0.5 * sp =>
            {
                l.x1 = l.x1.max(line.x1);
                l.hook_right = line.hook_right;
            }
            _ => joined.push(line),
        }
    }
    for bracket in &mut joined {
        // Its label's box starts just inside it. Of several, the best is one
        // that reads as a number, isn't as high as the bracket (whose hook
        // it would take in), and starts first (missing nothing).
        let label = boxes
            .iter()
            .filter(|f| f.x0 > bracket.x0 - 0.3 * sp && f.x0 < bracket.x0 + 2.5 * sp)
            .filter(|f| f.y0 > bracket.y + 0.2 * sp && f.y0 < bracket.y + 2.0 * sp)
            .min_by(|a, b| {
                let key = |f: &Found| {
                    let text = f.text.as_deref().unwrap_or_default();
                    let number = text.starts_with(|c: char| c.is_ascii_digit());
                    (!number, f.y1 - f.y0 > 2.3 * sp, f.x0)
                };
                let (a, b) = (key(a), key(b));
                (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2))
            });
        bracket.label = label.map(|f| f.text.clone().unwrap_or_default());
    }
    // A line with neither hook nor label can only go on from the system
    // before, so it starts where the system does.
    let edge = layout.left as f64 + 15.0 * sp;
    joined.retain(|b| b.starts() || b.x0 < edge);
    joined
}

/// Whether `line` is the top of a frame (around a rehearsal mark, say):
/// another line like it runs below, over the staff's `top`.
fn framed(clean: &GrayImage, line: &Bracket, top: f64, sp: f64) -> bool {
    let rows = (
        (line.y + 1.2 * sp) as i64,
        (line.y + 4.5 * sp).min(top - 0.3 * sp) as i64,
    );
    [0.25, 0.5, 0.75].iter().any(|part| {
        let x = (line.x0 + part * (line.x1 - line.x0)) as i64;
        (rows.0..=rows.1)
            .filter(|&y| is_ink(clean, x, y) && !is_ink(clean, x, y - 1))
            .filter_map(|y| follow_line(clean, x, y, sp))
            .any(|l| (l.x0 - line.x0).abs() < 1.5 * sp && (l.x1 - line.x1).abs() < 1.5 * sp)
    })
}

/// The thin horizontal line through the ink at `x`, `y`, followed both
/// ways over short breaks; `None` if what is there isn't thin.
fn follow_line(clean: &GrayImage, x: i64, y: i64, sp: f64) -> Option<Bracket> {
    let thin = (0.35 * sp).max(3.0) as i64;
    let gap = (0.5 * sp).max(3.0) as i64;
    // The ink in column `x` that goes on from row `y`: its middle row, or
    // `None` if there is none or it is more than a line.
    let at = |x: i64, y: i64| {
        let start = [y, y - 1, y + 1]
            .into_iter()
            .find(|&y| is_ink(clean, x, y))?;
        let (mut top, mut bottom) = (start, start);
        while bottom - top < thin && is_ink(clean, x, top - 1) {
            top -= 1;
        }
        while bottom - top < thin && is_ink(clean, x, bottom + 1) {
            bottom += 1;
        }
        (bottom - top < thin).then_some((top + bottom) / 2)
    };
    let start = at(x, y)?;
    let follow = |step: i64| {
        let (mut end, mut row) = (x, start);
        let mut x = x + step;
        while (x - end).abs() <= gap {
            if let Some(y) = at(x, row) {
                (end, row) = (x, y);
            }
            x += step;
        }
        (end, row)
    };
    let (left, right) = (follow(-1), follow(1));
    // A hook goes down from the line's end for at least a space.
    let hook = |(x, y): (i64, i64)| {
        let reach = (0.4 * sp).max(2.0) as i64;
        let rows = (y + 2)..=(y + (0.9 * sp) as i64);
        let count = rows.clone().count();
        (x - reach..=x + reach)
            .any(|x| 10 * rows.clone().filter(|&y| is_ink(clean, x, y)).count() >= 8 * count)
    };
    Some(Bracket {
        x0: left.0 as f64,
        x1: right.0 as f64,
        y: start as f64,
        hook_left: hook(left),
        hook_right: hook(right),
        label: None,
    })
}

fn is_ink(image: &GrayImage, x: i64, y: i64) -> bool {
    x >= 0
        && y >= 0
        && (x as u32) < image.width()
        && (y as u32) < image.height()
        && image.get_pixel(x as u32, y as u32)[0] == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::analyze_page_with;
    use image::Luma;
    use transcribr_sanitize::RawStructure;

    const SP: u32 = 12;

    /// Two systems of one staff each, x 20 to 620, their top lines at 80
    /// and 240, with barlines every 150.
    fn page() -> GrayImage {
        let mut image = GrayImage::from_pixel(640, 320, Luma([255]));
        for top in [80, 240] {
            for line in 0..5 {
                fill(&mut image, 20, top + line * SP, 620, top + line * SP + 1);
            }
            for x in [170, 320, 470, 619] {
                fill(&mut image, x, top, x + 1, top + 4 * SP + 1);
            }
        }
        image
    }

    fn fill(image: &mut GrayImage, x0: u32, y0: u32, x1: u32, y1: u32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                image.put_pixel(x, y, Luma([0]));
            }
        }
    }

    /// A bracket's line, with its hooks; and what the detector finds of it.
    fn bracket(
        image: &mut GrayImage,
        (x0, x1): (u32, u32),
        y: u32,
        (left, right): (bool, bool),
    ) -> Found {
        fill(image, x0, y, x1, y + 1);
        for (x, hook) in [(x0, left), (x1, right)] {
            if hook {
                fill(image, x, y, x + 1, y + 24);
            }
        }
        // Loosely, as it does.
        found("volta", (x0 + 9, x1 - 14), (y + 1, y + 30), None)
    }

    fn found(class: &str, x: (u32, u32), y: (u32, u32), text: Option<&str>) -> Found {
        Found {
            class: class.into(),
            score: 0.9,
            x0: x.0 as f64,
            y0: y.0 as f64,
            x1: x.1 as f64,
            y1: y.1 as f64,
            text: text.map(str::to_string),
        }
    }

    fn label(x: u32, y: u32, text: &str) -> Found {
        found("volta", (x + 6, x + 24), (y + 10, y + 28), Some(text))
    }

    /// The structure of every measure of the page, without its barlines'.
    fn read(image: &GrayImage, found: &[Found]) -> Vec<RawStructure> {
        let layout = analyze_page_with(image, Some(found));
        let measures = layout.systems.into_iter().flat_map(|s| s.measures);
        let read: Vec<RawStructure> = measures.map(|m| m.structure).collect();
        assert_eq!(read.len(), 8);
        read
    }

    /// A measure, the ending that starts there, and the one that ends there
    /// (and whether it is hooked down).
    type Ending<'a> = (usize, Option<&'a str>, Option<(&'a str, bool)>);

    fn endings(read: &[RawStructure]) -> Vec<Ending<'_>> {
        read.iter()
            .enumerate()
            .filter(|(_, s)| s.ending_start.is_some() || s.ending_stop.is_some())
            .map(|(i, s)| {
                let stop = s.ending_stop.as_ref().map(|(n, hook)| (n.as_str(), *hook));
                (i, s.ending_start.as_deref(), stop)
            })
            .collect()
    }

    #[test]
    fn endings_are_read_with_their_numbers_and_hooks() {
        let mut image = page();
        let all = [
            bracket(&mut image, (171, 465), 40, (true, true)),
            label(171, 40, "1."),
            bracket(&mut image, (476, 610), 40, (true, false)),
            // Its hook read as a digit.
            label(476, 40, "12."),
        ];
        assert_eq!(
            endings(&read(&image, &all)),
            [
                (1, Some("1"), None),
                (2, None, Some(("1", true))),
                (3, Some("2"), Some(("2", false))),
            ]
        );
    }

    #[test]
    fn a_broken_line_is_one_bracket_and_words_take_the_next_number() {
        let mut image = page();
        let all = [
            bracket(&mut image, (171, 316), 40, (true, true)),
            label(171, 40, "1.,2.,3..."),
            bracket(&mut image, (326, 610), 40, (true, true)),
            label(326, 40, "On cue"),
        ];
        for x in [400, 520] {
            for y in 40..=41 {
                for x in x..x + 5 {
                    image.put_pixel(x, y, Luma([255]));
                }
            }
        }
        assert_eq!(
            endings(&read(&image, &all)),
            [
                (1, Some("1, 2, 3"), Some(("1, 2, 3", true))),
                (2, Some("4"), None),
                (3, None, Some(("4", true))),
            ]
        );
    }

    #[test]
    fn an_ending_goes_on_over_the_next_system() {
        let mut image = page();
        let all = [
            bracket(&mut image, (476, 618), 40, (true, false)),
            label(476, 40, "1."),
            bracket(&mut image, (60, 165), 200, (false, true)),
            bracket(&mut image, (176, 310), 200, (true, false)),
            label(176, 200, "2."),
        ];
        assert_eq!(
            endings(&read(&image, &all)),
            [
                (3, Some("1"), None),
                (4, None, Some(("1", true))),
                (5, Some("2"), Some(("2", false))),
            ]
        );
    }

    #[test]
    fn a_box_without_a_bracket_is_no_ending() {
        let mut image = page();
        // Letters, where the detector took a word for one.
        for x in (200..300).step_by(12) {
            fill(&mut image, x, 45, x + 2, 60);
            fill(&mut image, x, 45, x + 7, 47);
        }
        let all = [found("volta", (198, 304), (43, 62), Some("Vers 3"))];
        assert!(endings(&read(&image, &all)).is_empty());
    }

    #[test]
    fn numbers_are_made_out_of_labels() {
        for (label, expected, numbers) in [
            ("1.", 1, "1"),
            ("2.", 1, "2"),
            ("12.", 2, "2"),
            ("22.", 1, "2"),
            ("1.,2.,3...", 1, "1, 2, 3"),
            ("2.3..", 1, "1, 2, 3"),
            ("On cue", 2, "2"),
            ("Last 3 x", 2, "2"),
            ("", 1, "1"),
        ] {
            assert_eq!(ending_numbers(label, expected), numbers, "{label}");
        }
    }

    #[test]
    fn a_framed_mark_is_no_ending() {
        let mut image = page();
        let all = [
            bracket(&mut image, (171, 316), 30, (true, true)),
            label(171, 30, "Vers 3"),
        ];
        assert!(!endings(&read(&image, &all)).is_empty());
        fill(&mut image, 171, 54, 317, 55);
        assert!(endings(&read(&image, &all)).is_empty());
    }

    #[test]
    fn signs_mark_their_bars_and_to_coda_is_a_jump() {
        let image = page();
        let segno = found("segno", (22, 40), (40, 66), None);
        let first = found("coda", (430, 460), (40, 70), None);
        let coda = found("coda", (24, 54), (200, 230), None);
        let to = found("text", (400, 428), (46, 64), Some("To"));
        for all in [
            vec![segno.clone(), first.clone(), coda.clone(), to],
            // The word not read.
            vec![segno, first, coda],
        ] {
            let read = read(&image, &all);
            assert!(read[0].segno);
            assert_eq!(read[2].jumps, ["To Coda"]);
            assert!(!read[2].coda && read[4].coda);
        }
    }
}
