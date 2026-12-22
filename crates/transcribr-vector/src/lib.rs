//! Reading sheet music exactly from a vector PDF (PLAN.md §3): a PDF
//! exported from notation software draws every notehead, rest, clef and
//! accidental as a glyph of a SMuFL music font, so nothing has to be
//! recognized in pixels. The result is the same [`PageLayout`] the image
//! pipeline builds, so everything after it is shared.

pub mod extract;
mod marks;
mod read;

pub use extract::{extract, Fill, Glyph, Line, VectorPage, DPI};
pub use marks::{slide_glyph, wavy_lines, Stroke};
mod parts;

pub use read::{read_page, StaffLook};
use transcribr_omr::PageLayout;

/// The layout of each page of the PDF in `data`, or `None` for a page
/// that draws no SMuFL music glyphs (a scan, or music drawn as plain
/// outlines), which must be read from its image instead. Each staff is
/// matched to its part across the whole document (see [`parts`]).
pub fn read_pdf(data: Vec<u8>) -> Result<Vec<Option<PageLayout>>, String> {
    let mut read: Vec<Option<parts::Looked>> =
        extract(data)?.iter().map(read::read_page_looks).collect();
    parts::assign(&mut read);
    Ok(read
        .into_iter()
        .map(|r| r.map(|(layout, _)| layout))
        .collect())
}
