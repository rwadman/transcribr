//! What shapes how a piece is played through: repeats, numbered
//! endings, special barlines, and the jumps (segno, coda, D.S., D.C.,
//! Fine).

/// A measure's part in the form of the piece. Everything defaults to
/// "nothing special".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    /// A repeat starts at the measure's left barline.
    pub repeat_start: bool,
    /// A repeat ends at its right barline.
    pub repeat_end: bool,
    /// Its right barline, unless a repeat sign says more.
    pub right_bar: BarStyle,
    /// A numbered ending starts here: its numbers as printed ("1", "1, 2").
    pub ending_start: Option<String>,
    /// A numbered ending ends here, with a hook down (`true`) or open.
    pub ending_stop: Option<(String, bool)>,
    pub segno: bool,
    pub coda: bool,
    /// Instructions printed over the measure: "D.S. al Coda", "To Coda",
    /// "Fine", …
    pub jumps: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarStyle {
    #[default]
    Regular,
    Double,
    Final,
}
