//! Reading bars again once a person has said where they are: a line that
//! recognition missed has no notes yet, and where a barline or a staff was
//! wrong, so may the notes be. Only the part of the page around the line
//! is looked at, which takes a fraction of the time the page took.

use image::GrayImage;
use transcribr_input::preprocess::{binarize_sauvola, denoise};
use transcribr_omr::{
    detect_staves, fit_staff, given_staff, middle, on_staff, read_given, system_at, GivenBar,
    Staff, StaffLayout,
};
use transcribr_sanitize::{RawSystem, Reread, RereadLine, Structure, SystemBars};

/// How much of the page above and below a line is read with it, in staff
/// spaces: ledger lines, dynamics and text reach out to nine.
const AROUND: f64 = 12.0;

/// Reads the bars in `lines` ([`Structure::to_reread`]) of `structure`.
/// `page` gives a page as recognition straightened it
/// ([`RecognizedPage::display`](crate::RecognizedPage::display)); bars on a
/// page it doesn't have are left out. `on_line` is called before each line
/// with its index in `lines`.
pub fn reread(
    structure: &Structure,
    lines: &[RereadLine],
    mut page: impl FnMut(usize) -> Option<GrayImage>,
    mut on_line: impl FnMut(usize),
) -> Vec<Reread> {
    let mut read = Vec::new();
    let mut open: Option<(usize, GrayImage)> = None;
    for (i, wanted) in lines.iter().enumerate() {
        let Some(line) = structure.systems.get(wanted.line) else {
            continue;
        };
        on_line(i);
        if open.as_ref().is_none_or(|(index, _)| *index != line.page) {
            open = page(line.page).map(|image| (line.page, image));
        }
        let Some((_, image)) = &open else {
            continue;
        };
        let others = others_on_page(structure, wanted.line);
        read.extend(read_line(image, line, &others, &wanted.bars));
    }
    read
}

/// The other lines on the page of line `line`, which must exist.
fn others_on_page(structure: &Structure, line: usize) -> Vec<&SystemBars> {
    let page = structure.systems[line].page;
    let systems = structure.systems.iter().enumerate();
    systems
        .filter(|(k, other)| *k != line && other.page == page)
        .map(|(_, other)| other)
        .collect()
}

/// Each staff of `line`, fitted to the ink.
fn staves_of<'a>(
    ink: &'a GrayImage,
    line: &'a SystemBars,
) -> impl Iterator<Item = StaffLayout> + 'a {
    let (x0, x1) = columns(line, ink.width());
    let staves = line.staves.iter();
    staves.map(move |&s| given_staff(ink, s, x0, x1))
}

/// The first and last column of `line`'s bars.
fn columns(line: &SystemBars, width: u32) -> (u32, u32) {
    let x0 = line.bars.iter().map(|b| b.x0).min().unwrap_or(0);
    let x1 = line.bars.iter().map(|b| b.x1).max().unwrap_or(width);
    (x0, x1)
}

/// Finds the staves of line `line` of `structure`, which someone has just
/// drawn in, on `page` (as for [`reread()`]): those in the box drawn, or if
/// it was `clicked` instead, all of the system at that row. Those the line
/// has now are a guess by the lines around it, which is kept if more of its
/// staves are there than are found otherwise. `None` if none are found.
pub fn find_staves(
    structure: &Structure,
    line: usize,
    page: &GrayImage,
    clicked: Option<u32>,
) -> Option<Vec<(u32, u32)>> {
    let drawn = structure.systems.get(line)?;
    let others = others_on_page(structure, line);
    let ink = match clicked {
        Some(_) => denoise(&binarize_sauvola(page, 25, 0.2)),
        None => Strip::around(page, drawn)?.ink(),
    };
    let (x0, x1) = columns(drawn, page.width());
    let free = |staff: &Staff| {
        let mut taken = others.iter().flat_map(|l| &l.staves);
        !taken.any(|s| s.0 as f64 <= staff.bottom() && s.1 as f64 >= staff.top())
    };
    let staves = detect_staves(&ink).into_iter().filter(free);
    let found: Vec<Staff> = match clicked {
        Some(y) => {
            let staves = staves.map(|s| on_staff(&ink, s, (x0, x1))).collect();
            system_at(&ink, staves, y as f64)
        }
        None => {
            let top = drawn.staves.iter().map(|s| s.0).min()? as f64;
            let bottom = drawn.staves.iter().map(|s| s.1).max()? as f64;
            staves
                .filter(|s| (top..=bottom).contains(&s.line_ys[2]))
                .collect()
        }
    };
    let fit = |s: &(u32, u32)| fit_staff(&ink, s.0 as f64, s.1 as f64, x0, x1);
    let guess: Option<Vec<Staff>> = drawn.staves.iter().map(fit).collect();
    let guess = guess.filter(|g| {
        let apart = g.windows(2).all(|w| w[0].bottom() < w[1].top());
        g.len() > found.len() && apart && g.iter().all(free)
    });
    let staves = guess.unwrap_or(found);
    let rows = |s: &Staff| (s.top().floor().max(0.0) as u32, s.bottom().ceil() as u32);
    (!staves.is_empty()).then(|| staves.iter().map(rows).collect())
}

/// Finds the bars of line `line` of `structure`, which someone has just
/// drawn in, on `page` (as for [`reread()`]), with what is in them: for
/// [`Structure::fill_line`]. `None` if there is no staff or no bar there.
pub fn find_bars(structure: &Structure, line: usize, page: &GrayImage) -> Option<RawSystem> {
    let drawn = structure.systems.get(line)?;
    let others = others_on_page(structure, line);
    let strip = Strip::around(page, drawn)?;
    let ink = strip.ink();
    let (x0, x1) = columns(drawn, page.width());
    let overlaps = |staff: &Staff| {
        let mut staves = others.iter().flat_map(|l| &l.staves);
        staves.any(|s| s.0 as f64 <= staff.bottom() && s.1 as f64 >= staff.top())
    };

    // A box is seldom drawn right on the staff lines: the staves in it
    // are what is meant, if there are as many as expected.
    let top = drawn.staves.iter().map(|s| s.0).min()?;
    let bottom = drawn.staves.iter().map(|s| s.1).max()?;
    let inside: Vec<Staff> = detect_staves(&ink)
        .into_iter()
        .filter(|s| (top as f64..=bottom as f64).contains(&s.line_ys[2]))
        .filter(|s| !overlaps(s))
        .collect();
    let own = if inside.len() == drawn.staves.len() {
        inside
    } else {
        let fit = |s: &(u32, u32)| fit_staff(&ink, s.0 as f64, s.1 as f64, x0, x1);
        drawn.staves.iter().map(fit).collect::<Option<_>>()?
    };
    let beside = own.iter().any(overlaps);
    // As long as it was drawn, or as the lines on the page mostly are.
    let (mut starts, mut ends): (Vec<u32>, Vec<u32>) = others
        .iter()
        .filter(|l| !l.bars.is_empty())
        .map(|l| columns(l, page.width()))
        .unzip();
    let usual = (
        middle(&mut starts).map_or(x0, |x| x.min(x0)),
        middle(&mut ends).map_or(x1, |x| x.max(x1)),
    );
    let on_staff = |s| on_staff(&ink, s, usual);
    let mut staves: Vec<StaffLayout> = own.into_iter().map(on_staff).collect();
    if beside {
        // Another line is beside it (a coda set apart): the staff found
        // may be that one's, or run on into it.
        for staff in &mut staves {
            let (left, right) = (staff.left.max(x0), staff.right.min(x1));
            (staff.left, staff.right) = if left < right {
                (left, right)
            } else {
                (x0, x1)
            };
        }
    }
    staves.extend(others.iter().flat_map(|l| staves_of(&ink, l)));
    let found = strip.symbols();
    let system = transcribr_omr::find_bars(&ink, staves, drawn.staves.len(), found.as_deref());
    let any = system.staves.iter().any(|s| !s.measures.is_empty());
    any.then_some(system)
}

/// The (staff, bar)s in `wanted` of `line`, on `page`. The whole line is
/// read, as what a bar holds can depend on those beside it (a sign that
/// repeats two bars).
fn read_line(
    page: &GrayImage,
    line: &SystemBars,
    others: &[&SystemBars],
    wanted: &[(usize, usize)],
) -> Vec<Reread> {
    let Some(strip) = Strip::around(page, line) else {
        return Vec::new();
    };
    let ink = strip.ink();
    let staves: Vec<StaffLayout> = std::iter::once(line)
        .chain(others.iter().copied())
        .flat_map(|l| staves_of(&ink, l))
        .collect();
    let mut order: Vec<usize> = (0..line.bars.len()).collect();
    order.sort_by_key(|&i| line.bars[i].x0);
    let found = strip.symbols();
    // Staves with barlines of their own are read with those, each time with
    // the whole line around them.
    let bars_on = |staff: usize| -> Vec<GivenBar> {
        let bars = order.iter().map(|&i| &line.bars[i]);
        bars.map(|b| GivenBar {
            x0: b.on(staff).0,
            x1: b.on(staff).1,
            rest: b.multi_rest.is_some_and(|c| c >= 2),
        })
        .collect()
    };
    let mut read: Vec<(Vec<GivenBar>, RawSystem)> = Vec::new();
    for &(staff, _) in wanted {
        let bars = bars_on(staff);
        if !read.iter().any(|(b, _)| *b == bars) {
            let staves: Vec<StaffLayout> = staves.clone();
            let system = read_given(&ink, staves, line.staves.len(), &bars, found.as_deref());
            read.push((bars, system));
        }
    }
    wanted
        .iter()
        .filter_map(|&(staff, bar)| {
            let at = order.iter().position(|&i| i == bar)?;
            let own = bars_on(staff);
            let (_, read) = read.iter().find(|(bars, _)| *bars == own)?;
            let (x0, x1) = line.bars[bar].on(staff);
            Some(Reread {
                page: line.page,
                staff: *line.staves.get(staff)?,
                x0,
                x1,
                measure: read.staves.get(staff)?.measures.get(at)?.clone(),
            })
        })
        .collect()
}

/// The rows of a page around a line.
struct Strip {
    image: GrayImage,
    /// The page's row it starts at.
    y0: u32,
    page_height: u32,
}

impl Strip {
    fn around(page: &GrayImage, line: &SystemBars) -> Option<Strip> {
        let top = line.staves.iter().map(|s| s.0).min()?;
        let bottom = line.staves.iter().map(|s| s.1).max()?;
        let tallest = line.staves.iter().map(|s| s.1.saturating_sub(s.0)).max()?;
        let margin = (AROUND * tallest as f64 / 4.0) as u32;
        let y0 = top.saturating_sub(margin);
        let y1 = bottom.saturating_add(margin).min(page.height());
        if y1 <= y0 || page.width() == 0 {
            return None;
        }
        let image = image::imageops::crop_imm(page, 0, y0, page.width(), y1 - y0).to_image();
        Some(Strip {
            image,
            y0,
            page_height: page.height(),
        })
    }

    /// The ink in it, cleaned up as recognition does, in its place on a
    /// page that is blank elsewhere.
    fn ink(&self) -> GrayImage {
        let ink = denoise(&binarize_sauvola(&self.image, 25, 0.2));
        let mut page = GrayImage::from_pixel(ink.width(), self.page_height, image::Luma([255]));
        image::imageops::replace(&mut page, &ink, 0, self.y0 as i64);
        page
    }

    /// What the learned detector finds in it, where it is on the page.
    fn symbols(&self) -> Option<Vec<transcribr_omr::learned::Found>> {
        let mut found = crate::learned_symbols(&self.image)?;
        for f in &mut found {
            f.y0 += self.y0 as f64;
            f.y1 += self.y0 as f64;
        }
        Some(found)
    }
}
