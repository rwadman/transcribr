//! Optical music recognition: staff detection, page layout (barlines,
//! systems, measures, multi-bar rests), and conversion of what was found
//! into the sanitizer's raw input.

mod accidentals;
mod debug;
mod digits;
mod events;
mod form;
mod layout;
pub mod learned;
pub mod lyrics;
mod markings;
mod multirest;
mod notes;
pub mod parts;
mod rests;
mod signatures;
mod staff;
mod text;
mod ties;

pub use debug::draw_layout_overlay;
pub use digits::{DigitReading, DigitTemplates, Glyph, GLYPH_HEIGHT, GLYPH_WIDTH};
pub use events::{staff_events, staff_events_at, PrintedMark, TupletNumber};
pub use layout::{
    analyze_page, analyze_page_with, find_bars, given_staff, middle, on_staff, read_given,
    remove_staff_lines, system_at, Barline, GivenBar, MeasureBox, PageLayout, StaffLayout,
    SystemLayout, OVER_BARLINE,
};
pub use markings::{Dynamic, Hairpin};
pub use multirest::MultiRest;
pub use notes::{detect_heads, Head, HeadKind, Stem};
pub use parts::StaffLook;
pub use rests::{detect_rests, Rest, RestKind};
pub use signatures::{
    read_header, shapes_in, time_halves, with_attachments, HeaderReading, Sample, Shape,
    SignatureTemplates, Symbol,
};
pub use staff::{detect_staves, fit_staff, Staff};
pub use text::{
    chord_sequence, is_jump, is_music, metronome_note, text_markings, tuplet_ratio, HeaderLine,
    TextLine,
};
