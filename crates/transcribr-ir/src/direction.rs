//! Markings printed over or under the music: dynamics, hairpins,
//! rehearsal marks, tempo marks and other text.

use crate::Rational;

/// A marking at `offset` from the start of its measure.
#[derive(Clone, Debug, PartialEq)]
pub struct Direction {
    pub offset: Rational,
    pub kind: DirectionKind,
    /// Printed under the staff (dynamics, mostly) rather than over it.
    pub below: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirectionKind {
    /// "p", "mf", "sfz", … (MusicXML's dynamics element names).
    Dynamic(String),
    /// A hairpin opens (crescendo) or closes (diminuendo) from here…
    WedgeStart { crescendo: bool },
    /// …to here.
    WedgeStop,
    /// A rehearsal mark: "A", "5", …
    Rehearsal(String),
    /// A metronome mark: `per_minute` beats of `beat` (a note value, as a
    /// fraction of a whole note; dotted if `dotted`).
    Tempo {
        beat: Rational,
        dotted: bool,
        per_minute: u32,
    },
    /// Any other text: "Swing", "Solo", "Stagger breathe", …
    Words(String),
}
