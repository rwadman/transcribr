//! Dynamics and hairpins on a scan. The learned detector says where they
//! are; a hairpin's direction and its ends come from the ink, since the
//! detector has one class for both directions and places the ends of long
//! ones loosely, often in several overlapping boxes.

use image::GrayImage;
use transcribr_sanitize::RawMarkingKind;

use crate::layout::StaffLayout;
use crate::learned::Found;
use crate::staff::Staff;

/// The dynamics there are, among those the detector's letters can make.
const SIGNS: [&str; 20] = [
    "p", "pp", "ppp", "pppp", "mp", "mf", "f", "ff", "fff", "ffff", "fp", "pf", "sf", "sfp",
    "sfpp", "sfz", "sffz", "fz", "rf", "rfz",
];

/// A dynamic as printed: its letters, from `x0` to `x1`, centred on `y`.
#[derive(Clone, Debug, PartialEq)]
pub struct Dynamic {
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub letters: String,
}

/// A hairpin as printed, from `x0` to `x1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hairpin {
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub crescendo: bool,
}

impl Hairpin {
    /// The columns where it starts and ends in the music. From one dynamic
    /// to another, it starts and ends where they are: they only make room
    /// for each other on the page.
    pub fn ends(&self, dynamics: &[Dynamic], sp: f64) -> (f64, f64) {
        let beside = |from: f64, to: f64| from - to > -0.5 * sp && from - to < 1.5 * sp;
        let level = |d: &&Dynamic| (d.y - self.y).abs() < 2.0 * sp;
        let first = dynamics
            .iter()
            .filter(level)
            .find(|d| beside(self.x0, d.x1));
        let last = dynamics
            .iter()
            .filter(level)
            .find(|d| beside(d.x0, self.x1));
        (
            first.map_or(self.x0, |d| d.x0),
            // Its end can reach just over the next barline.
            last.map_or(self.x1 - 0.5 * sp, |d| d.x0),
        )
    }
}

/// The dynamics and hairpins among `found` around each of a page's
/// `staves`, as [`MeasureBox::markings`](crate::MeasureBox::markings) has
/// them; `clean` is the page without its staff lines, ink `0`.
pub(crate) fn markings(
    clean: &GrayImage,
    staves: &[StaffLayout],
    found: &[Found],
) -> Vec<Vec<(f64, RawMarkingKind, bool)>> {
    let mut near: Vec<Vec<&Found>> = vec![Vec::new(); staves.len()];
    for f in found {
        if f.class != "hairpin" && !f.class.starts_with("dynamic") {
            continue;
        }
        if let Some(k) = staff_of(f, staves) {
            near[k].push(f);
        }
    }
    staves
        .iter()
        .zip(near)
        .map(|(StaffLayout { staff, .. }, near)| {
            let sp = staff.staff_space;
            let under = |y: f64| y > staff.bottom();
            let dynamics = dynamics(clean, &near, sp);
            let mut out = Vec::new();
            for h in hairpins(clean, &near, sp) {
                let (start, stop) = h.ends(&dynamics, sp);
                let crescendo = h.crescendo;
                out.push((start, RawMarkingKind::WedgeStart { crescendo }, under(h.y)));
                out.push((stop, RawMarkingKind::WedgeStop, under(h.y)));
            }
            for d in dynamics.into_iter().filter(|d| !d.letters.is_empty()) {
                out.push((d.x0, RawMarkingKind::Dynamic(d.letters), under(d.y)));
            }
            out
        })
        .collect()
}

/// The staff a dynamic or hairpin belongs to: the nearest, within six
/// spaces.
fn staff_of(f: &Found, staves: &[StaffLayout]) -> Option<usize> {
    let y = f.y();
    let away = |s: &Staff| (s.top() - y).max(y - s.bottom());
    let (k, d) = staves
        .iter()
        .enumerate()
        .map(|(k, s)| (k, away(&s.staff)))
        // About halfway between two, it is under the upper one: only singers
        // have theirs over the staff, and those are close to it.
        .min_by(|a, b| {
            let far = |(k, d): &(usize, f64)| {
                let over = y < staves[*k].staff.top();
                d * if over { 1.3 } else { 1.0 }
            };
            far(a).total_cmp(&far(b))
        })?;
    let sp = staves[k].staff.staff_space;
    // Marks in the margins (the holes of a binding, say) can look like
    // letters.
    let (left, right) = (staves[k].left as f64, staves[k].right as f64);
    let beside = f.x1 < left || f.x0 > right;
    // Not across a staff.
    (!beside && d > 0.3 * sp && d < 6.0 * sp).then_some(k)
}

/// The dynamics among `found`, with letters found apart joined up.
fn dynamics(clean: &GrayImage, found: &[&Found], sp: f64) -> Vec<Dynamic> {
    let mut signs: Vec<(&Found, &str)> = Vec::new();
    for &f in found {
        let letters = match f.class.as_str() {
            "dynamicP" => "p",
            "dynamicM" => "m",
            "dynamicF" => "f",
            "dynamicS" => "s",
            "dynamicZ" => "z",
            "dynamicR" => "r",
            "dynamicPP" => "pp",
            "dynamicMP" => "mp",
            "dynamicMF" => "mf",
            "dynamicFF" => "ff",
            // A rarer one; the detector doesn't say which.
            "dynamicOther" => ending_in_p(clean, f, sp).unwrap_or(""),
            _ => continue,
        };
        // Two readings of one sign: the surer one.
        let same = |g: &Found| {
            let shared = f.x1.min(g.x1) - f.x0.max(g.x0);
            (f.y() - g.y()).abs() < sp && shared > 0.5 * (f.x1 - f.x0).min(g.x1 - g.x0)
        };
        match signs.iter_mut().find(|(g, _)| same(g)) {
            Some(other) if other.0.score < f.score => *other = (f, letters),
            Some(_) => {}
            None => signs.push((f, letters)),
        }
    }
    signs.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
    let mut out: Vec<(Dynamic, bool)> = Vec::new();
    for (f, letters) in signs {
        let joined = out
            .iter_mut()
            .find(|(d, _)| (d.y - f.y()).abs() < 0.8 * sp && f.x0 - d.x1 < 0.4 * sp);
        match joined {
            Some((d, known)) => {
                d.x1 = d.x1.max(f.x1);
                d.letters.push_str(letters);
                *known &= !letters.is_empty();
            }
            None => out.push((
                Dynamic {
                    x0: f.x0,
                    x1: f.x1,
                    y: f.y(),
                    letters: letters.into(),
                },
                !letters.is_empty(),
            )),
        }
    }
    out.into_iter()
        .map(|(mut d, known)| {
            // Half of a sign read, or letters that make none.
            if !known || !SIGNS.contains(&d.letters.as_str()) {
                d.letters.clear();
            }
            d
        })
        .collect()
}

/// The rarer dynamic in box `f` if it is an "fp" or an "sfp", told by its
/// outline; their proportions are the same in the usual music fonts.
fn ending_in_p(clean: &GrayImage, f: &Found, sp: f64) -> Option<&'static str> {
    let edge = |v: f64, size: u32| (v.round().max(0.0) as u32).min(size);
    let (x0, x1) = (
        edge(f.x0 - 0.1 * sp, clean.width()),
        edge(f.x1 + 0.1 * sp, clean.width()),
    );
    let (y0, y1) = (
        edge(f.y0 - 0.1 * sp, clean.height()),
        edge(f.y1 + 0.1 * sp, clean.height()),
    );
    let ink: Vec<(f64, f64)> = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| clean.get_pixel(x, y)[0] == 0)
        .map(|(x, y)| (x as f64, y as f64))
        .collect();
    let least = |v: &mut dyn Iterator<Item = f64>| v.min_by(f64::total_cmp);
    let most = |v: &mut dyn Iterator<Item = f64>| v.max_by(f64::total_cmp);
    let (left, right) = (
        least(&mut ink.iter().map(|p| p.0))?,
        most(&mut ink.iter().map(|p| p.0))?,
    );
    let (top, bottom) = (
        least(&mut ink.iter().map(|p| p.1))?,
        most(&mut ink.iter().map(|p| p.1))?,
    );
    let (w, h) = (right - left + 1.0, bottom - top + 1.0);
    // It ends in a small letter with a stem down to its foot: a p, not an
    // f or a z.
    let bowl = least(&mut ink.iter().filter(|p| p.0 >= left + 0.85 * w).map(|p| p.1))?;
    let foot = most(
        &mut ink
            .iter()
            .filter(|p| p.0 >= left + 0.5 * w && p.0 < left + 0.8 * w)
            .map(|p| p.1),
    )?;
    if !(0.12..0.4).contains(&((bowl - top) / h)) || (foot - top) / h < 0.78 || w > 1.6 * h {
        return None;
    }
    // Where the f's top is: further in, after an s.
    let hook = least(&mut ink.iter().filter(|p| p.1 < top + 0.1 * h).map(|p| p.0))?;
    match (hook - left) / h {
        x if (0.3..0.52).contains(&x) => Some("fp"),
        x if (0.52..0.75).contains(&x) => Some("sfp"),
        _ => None,
    }
}

/// The hairpins among `found`, traced in the ink, each once.
fn hairpins(clean: &GrayImage, found: &[&Found], sp: f64) -> Vec<Hairpin> {
    let mut boxes: Vec<&&Found> = found.iter().filter(|f| f.class == "hairpin").collect();
    boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out: Vec<Hairpin> = Vec::new();
    for f in boxes {
        let Some(h) = trace(clean, f, sp) else {
            continue;
        };
        let again = out.iter().any(|o| {
            let shared = o.x1.min(h.x1) - o.x0.max(h.x0);
            (o.y - h.y).abs() < sp && shared > 0.5 * (o.x1 - o.x0).min(h.x1 - h.x0)
        });
        if !again {
            out.push(h);
        }
    }
    out.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    out
}

/// A straight line, by its height at `x` = 0 and its slope.
#[derive(Clone, Copy)]
struct Stroke {
    y: f64,
    slope: f64,
}

impl Stroke {
    fn at(&self, x: f64) -> f64 {
        self.y + self.slope * x
    }
}

/// The hairpin in the detector's box `f`: its two lines, followed both
/// ways to where they end. `None` if there aren't two that close up.
fn trace(clean: &GrayImage, f: &Found, sp: f64) -> Option<Hairpin> {
    let (width, height) = (clean.width() as i64, clean.height() as i64);
    let left = (f.x0.round() as i64).clamp(0, width);
    let right = (f.x1.round() as i64).clamp(0, width);
    if ((right - left) as f64) < sp {
        return None;
    }
    let y0 = ((f.y0 - 0.5 * sp).round() as i64).clamp(0, height);
    let y1 = ((f.y1 + 0.5 * sp).round() as i64).clamp(0, height);
    let off = (0.12 * sp).max(1.0);

    // The middles of the thin strokes of ink in each column.
    let thin = (0.4 * sp).max(3.0) as i64;
    let columns: Vec<(f64, Vec<f64>)> = (left..right)
        .map(|x| {
            let mut middles = Vec::new();
            let mut from = None;
            for y in y0..=y1 {
                let ink = y < y1 && clean.get_pixel(x as u32, y as u32)[0] == 0;
                match (ink, from) {
                    (true, None) => from = Some(y),
                    (false, Some(start)) => {
                        if y - start <= thin {
                            middles.push((start + y - 1) as f64 / 2.0);
                        }
                        from = None;
                    }
                    _ => {}
                }
            }
            (x as f64, middles)
        })
        .collect();
    let on = |s: &Stroke, column: &(f64, Vec<f64>)| {
        let y = s.at(column.0);
        column.1.iter().any(|m| (m - y).abs() <= off)
    };

    // The line through the most columns, then the one through the most
    // columns that crosses it at one end.
    let some: Vec<&(f64, Vec<f64>)> = columns
        .iter()
        .step_by((columns.len() / 16).max(1))
        .collect();
    let mut strokes: Vec<(usize, Stroke)> = Vec::new();
    for (i, a) in some.iter().enumerate() {
        for b in &some[i + 1..] {
            if (b.0 - a.0) * 3.0 < (right - left) as f64 {
                continue;
            }
            for &p in &a.1 {
                for &q in &b.1 {
                    let slope = (q - p) / (b.0 - a.0);
                    if slope.abs() > 0.3 {
                        continue;
                    }
                    let y = p - slope * a.0;
                    let s = Stroke { y, slope };
                    let count = columns.iter().filter(|c| on(&s, c)).count();
                    if count * 2 >= columns.len() {
                        strokes.push((count, s));
                    }
                }
            }
        }
    }
    strokes.sort_by_key(|s| std::cmp::Reverse(s.0));
    let first = strokes.first()?.1;
    let (l, r) = (left as f64, right as f64);
    let opening = |s: &Stroke| (s.at(l) - first.at(l), s.at(r) - first.at(r));
    let second = strokes.iter().map(|(_, s)| *s).find(|s| {
        let (a, b) = opening(s);
        let (narrow, wide) = (a.abs().min(b.abs()), a.abs().max(b.abs()));
        // Continued from the line before, it starts already open.
        wide > 0.4 * sp && wide - narrow > 0.25 * sp && wide < 3.0 * sp
    })?;
    let (a, b) = opening(&second);
    let crescendo = a.abs() < b.abs();

    // Through all their columns: on a long, flat one, a small error in the
    // slope puts the tip far off.
    let fit = |s: Stroke| {
        let points: Vec<(f64, f64)> = columns
            .iter()
            .filter_map(|(x, middles)| {
                let y = s.at(*x);
                let near = middles
                    .iter()
                    .min_by(|a, b| (*a - y).abs().total_cmp(&(*b - y).abs()))?;
                ((near - y).abs() <= off).then_some((*x, *near))
            })
            .collect();
        let n = points.len().max(1) as f64;
        let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
        let my = points.iter().map(|p| p.1).sum::<f64>() / n;
        let xx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let xy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        let slope = xy / xx.max(1.0);
        Stroke {
            y: my - slope * mx,
            slope,
        }
    };
    let (first, second) = (fit(first), fit(second));

    // From the middle outwards while there is ink on either line, over
    // gaps no wider than those a bad scan leaves.
    let ink = |s: &Stroke, x: f64| {
        let y = s.at(x);
        let (from, to) = ((y - off).round() as i64, (y + off).round() as i64);
        (from..=to).any(|y| y >= 0 && y < height && clean.get_pixel(x as u32, y as u32)[0] == 0)
    };
    // Where the lines meet, it ends.
    let apart = first.slope - second.slope;
    let tip = (second.y - first.y) / apart;
    let follow = |step: f64| {
        let mut x = ((l + r) / 2.0).round();
        let mut last = x;
        while x >= 0.0 && x < width as f64 && (x - last).abs() <= 0.7 * sp {
            let past_tip = if crescendo { tip - x } else { x - tip };
            if past_tip > sp {
                break;
            }
            // Where it is open, both lines go on; one alone is something
            // else.
            if ink(&first, x) && ink(&second, x) {
                last = x;
            }
            x += step;
        }
        last
    };
    let (x0, x1) = (follow(-1.0), follow(1.0));
    let middle = (x0 + x1) / 2.0;
    (x1 - x0 >= 1.5 * sp).then_some(Hairpin {
        x0,
        x1,
        y: (first.at(middle) + second.at(middle)) / 2.0,
        crescendo,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    const SP: f64 = 10.0;

    fn staff(top: f64) -> StaffLayout {
        let staff = Staff {
            line_ys: [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| top + i * SP),
            staff_space: SP,
            line_thickness: 1.0,
        };
        StaffLayout {
            staff,
            left: 20,
            right: 300,
            barlines: Vec::new(),
        }
    }

    fn found(class: &str, score: f32, x: (f64, f64), y: (f64, f64)) -> Found {
        Found {
            class: class.into(),
            score,
            x0: x.0,
            y0: y.0,
            x1: x.1,
            y1: y.1,
            text: None,
        }
    }

    /// Two lines from `x0` to `x1` around `y`, open by `a` and by `b`.
    fn draw(page: &mut GrayImage, (x0, x1): (u32, u32), y: f64, (a, b): (f64, f64)) {
        for x in x0..=x1 {
            let t = (x - x0) as f64 / (x1 - x0) as f64;
            let half = (a + t * (b - a)) / 2.0;
            for y in [y - half, y + half] {
                page.put_pixel(x, y.round() as u32, Luma([0]));
            }
        }
    }

    #[test]
    fn a_long_hairpin_in_two_boxes_is_one_with_the_ink_s_ends() {
        let mut page = GrayImage::from_pixel(800, 300, Luma([255]));
        draw(&mut page, (100, 600), 200.0, (0.0, 13.0));
        // Lines broken up, as on a scan.
        for x in (150..600).step_by(40) {
            for y in 190..210 {
                page.put_pixel(x, y, Luma([255]));
                page.put_pixel(x + 1, y, Luma([255]));
            }
        }
        let all = [
            found("hairpin", 0.6, (180.0, 560.0), (193.0, 207.0)),
            found("hairpin", 0.5, (130.0, 640.0), (192.0, 208.0)),
        ];
        let refs: Vec<&Found> = all.iter().collect();
        let read = hairpins(&page, &refs, SP);
        assert_eq!(read.len(), 1, "{read:?}");
        assert!(read[0].crescendo);
        assert!((read[0].x0 - 100.0).abs() <= 3.0, "{read:?}");
        assert!((read[0].x1 - 600.0).abs() <= 3.0, "{read:?}");
    }

    #[test]
    fn a_swell_is_two_hairpins_and_one_can_start_open() {
        let mut page = GrayImage::from_pixel(800, 300, Luma([255]));
        draw(&mut page, (100, 200), 200.0, (0.0, 13.0));
        draw(&mut page, (212, 330), 200.0, (13.0, 0.0));
        // The rest of one from the line before.
        draw(&mut page, (400, 500), 200.0, (6.0, 13.0));
        // A lone line is none.
        draw(&mut page, (600, 700), 200.0, (0.0, 0.0));
        let all = [
            (100.0, 200.0),
            (212.0, 330.0),
            (400.0, 500.0),
            (600.0, 700.0),
        ]
        .map(|x| found("hairpin", 0.9, x, (193.0, 207.0)));
        let refs: Vec<&Found> = all.iter().collect();
        let read: Vec<_> = hairpins(&page, &refs, SP)
            .iter()
            .map(|h| (h.crescendo, (h.x0 / 5.0).round(), (h.x1 / 5.0).round()))
            .collect();
        assert_eq!(
            read,
            [(true, 20.0, 40.0), (false, 42.0, 66.0), (true, 80.0, 100.0)]
        );
    }

    #[test]
    fn fp_and_sfp_are_told_by_their_outline() {
        let mut page = GrayImage::from_pixel(400, 100, Luma([255]));
        let mut fill = |x: (u32, u32), y: (u32, u32)| {
            for x in x.0..x.1 {
                for y in y.0..y.1 {
                    page.put_pixel(x, y, Luma([0]));
                }
            }
        };
        // An f (foot at the left, hook at the top) and a p (stem and
        // bowl), then the same after an s, then an f and a z.
        for (at, s, p) in [(20, 0, true), (100, 4, true), (200, 0, false)] {
            let f = at + s;
            if s > 0 {
                fill((at, at + 5), (26, 37));
            }
            fill((f, f + 6), (40, 44));
            fill((f + 5, f + 8), (24, 42));
            fill((f + 10, f + 16), (20, 22));
            fill((f + 17, f + 20), (26, if p { 44 } else { 37 }));
            fill((f + 20, f + 29), (26, 37));
        }
        let read = |x0: f64, x1: f64| {
            ending_in_p(
                &page,
                &found("dynamicOther", 0.9, (x0, x1), (20.0, 44.0)),
                SP,
            )
        };
        assert_eq!(read(20.0, 49.0), Some("fp"));
        assert_eq!(read(100.0, 133.0), Some("sfp"));
        assert_eq!(read(200.0, 229.0), None);
    }

    #[test]
    fn dynamics_go_to_their_staff_and_letters_join() {
        let page = GrayImage::from_pixel(400, 400, Luma([255]));
        let (a, b) = (staff(100.0), staff(240.0));
        let all = [
            // Under the first staff.
            found("dynamicMF", 0.9, (50.0, 75.0), (160.0, 175.0)),
            // The same sign read twice.
            found("dynamicF", 0.4, (62.0, 75.0), (160.0, 175.0)),
            // "sfz" in letters, over the second.
            found("dynamicS", 0.9, (100.0, 107.0), (215.0, 230.0)),
            found("dynamicF", 0.9, (107.0, 119.0), (213.0, 232.0)),
            found("dynamicZ", 0.9, (119.0, 128.0), (215.0, 230.0)),
            // Letters that make no dynamic, and one in the margin.
            found("dynamicS", 0.9, (150.0, 157.0), (160.0, 175.0)),
            found("dynamicP", 0.9, (157.0, 169.0), (160.0, 175.0)),
            found("dynamicP", 0.9, (310.0, 322.0), (160.0, 175.0)),
            // Just past halfway to the second.
            found("dynamicP", 0.9, (250.0, 262.0), (184.0, 200.0)),
            // One whose letters aren't known: nothing there to tell by.
            found("dynamicOther", 0.9, (200.0, 230.0), (160.0, 175.0)),
        ];
        let read = markings(&page, &[a, b], &all);
        let dynamic = |x, letters: &str, below| (x, RawMarkingKind::Dynamic(letters.into()), below);
        assert_eq!(
            read[0],
            [dynamic(50.0, "mf", true), dynamic(250.0, "p", true)]
        );
        assert_eq!(read[1], [dynamic(100.0, "sfz", false)]);
    }
}
