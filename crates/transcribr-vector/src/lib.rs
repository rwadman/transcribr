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

pub use read::read_page;
use transcribr_omr::PageLayout;

/// The layout of each page of the PDF in `data`, or `None` for a page
/// that draws no SMuFL music glyphs (a scan, or music drawn as plain
/// outlines), which must be read from its image instead. Which part each
/// staff belongs to is for [`transcribr_omr::parts::assign`] to say, once
/// all pages are read.
pub fn read_pdf(data: Vec<u8>) -> Result<Vec<Option<PageLayout>>, String> {
    Ok(extract(data)?.iter().map(read_page).collect())
}
