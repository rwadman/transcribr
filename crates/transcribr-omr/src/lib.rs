//! Optical music recognition: staff detection, page layout (barlines,
//! systems, measures, multi-bar rests), and conversion of what was found
//! into the sanitizer's raw input.

mod debug;
mod digits;
mod layout;
mod multirest;
mod staff;

pub use debug::draw_layout_overlay;
pub use digits::{DigitReading, DigitTemplates, Glyph, GLYPH_HEIGHT, GLYPH_WIDTH};
pub use layout::{analyze_page, Barline, MeasureBox, PageLayout, StaffLayout, SystemLayout};
pub use multirest::MultiRest;
pub use staff::{detect_staves, Staff};
