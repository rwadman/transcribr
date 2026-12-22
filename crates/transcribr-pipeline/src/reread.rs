//! Reading bars again once a person has said where they are: a line that
//! recognition missed has no notes yet, and where a barline or a staff was
//! wrong, so may the notes be. Only the part of the page around the line
//! is looked at, which takes a fraction of the time the page took.

use image::GrayImage;
use transcribr_input::preprocess::{binarize_sauvola, denoise};
use transcribr_omr::{given_staff, read_given, GivenBar};
use transcribr_sanitize::{Reread, RereadLine, Structure, SystemBars};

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
        let others: Vec<&SystemBars> = structure
            .systems
            .iter()
            .enumerate()
            .filter(|(k, other)| *k != wanted.line && other.page == line.page)
            .map(|(_, other)| other)
            .collect();
        read.extend(read_line(image, line, &others, &wanted.bars));
    }
    read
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
    let staves = std::iter::once(line)
        .chain(others.iter().copied())
        .flat_map(|l| {
            let x0 = l.bars.iter().map(|b| b.x0).min().unwrap_or(0);
            let x1 = l.bars.iter().map(|b| b.x1).max().unwrap_or(page.width());
            let ink = &ink;
            l.staves.iter().map(move |&s| given_staff(ink, s, x0, x1))
        })
        .collect();
    let mut order: Vec<usize> = (0..line.bars.len()).collect();
    order.sort_by_key(|&i| line.bars[i].x0);
    let bars: Vec<GivenBar> = order
        .iter()
        .map(|&i| &line.bars[i])
        .map(|b| GivenBar {
            x0: b.x0,
            x1: b.x1,
            rest: b.multi_rest.is_some_and(|c| c >= 2),
        })
        .collect();
    let found = strip.symbols();
    let read = read_given(&ink, staves, line.staves.len(), &bars, found.as_deref());
    wanted
        .iter()
        .filter_map(|&(staff, bar)| {
            let at = order.iter().position(|&i| i == bar)?;
            Some(Reread {
                page: line.page,
                staff: *line.staves.get(staff)?,
                x0: line.bars[bar].x0,
                x1: line.bars[bar].x1,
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
