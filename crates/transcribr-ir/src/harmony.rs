//! Chord symbols: a chord's root, its kind and alterations, and a bass
//! note other than the root, at a point in a measure.

use crate::{Rational, Step};

/// A pitch class as a chord names it: a step and its alteration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChordNote {
    pub step: Step,
    pub alter: i8,
}

/// What kind of chord: the MusicXML `kind` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKind {
    Major,
    Minor,
    Augmented,
    Diminished,
    Dominant,
    MajorSeventh,
    MinorSeventh,
    DiminishedSeventh,
    AugmentedSeventh,
    HalfDiminished,
    MajorMinor,
    MajorSixth,
    MinorSixth,
    DominantNinth,
    MajorNinth,
    MinorNinth,
    Dominant11th,
    Major11th,
    Minor11th,
    Dominant13th,
    Major13th,
    Minor13th,
    SuspendedSecond,
    SuspendedFourth,
    Power,
    /// No chord ("N.C.").
    None,
    Other,
}

impl ChordKind {
    /// The MusicXML `<kind>` value.
    pub fn musicxml(self) -> &'static str {
        use ChordKind::*;
        match self {
            Major => "major",
            Minor => "minor",
            Augmented => "augmented",
            Diminished => "diminished",
            Dominant => "dominant",
            MajorSeventh => "major-seventh",
            MinorSeventh => "minor-seventh",
            DiminishedSeventh => "diminished-seventh",
            AugmentedSeventh => "augmented-seventh",
            HalfDiminished => "half-diminished",
            MajorMinor => "major-minor",
            MajorSixth => "major-sixth",
            MinorSixth => "minor-sixth",
            DominantNinth => "dominant-ninth",
            MajorNinth => "major-ninth",
            MinorNinth => "minor-ninth",
            Dominant11th => "dominant-11th",
            Major11th => "major-11th",
            Minor11th => "minor-11th",
            Dominant13th => "dominant-13th",
            Major13th => "major-13th",
            Minor13th => "minor-13th",
            SuspendedSecond => "suspended-second",
            SuspendedFourth => "suspended-fourth",
            Power => "power",
            None => "none",
            Other => "other",
        }
    }
}

/// A chord tone added, altered or left out, beyond what the kind says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Degree {
    /// The chord tone: 9 for a ninth.
    pub value: u8,
    pub alter: i8,
    pub kind: DegreeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DegreeKind {
    Add,
    Alter,
    Subtract,
}

/// A chord symbol at `offset` from the start of its measure.
#[derive(Clone, Debug, PartialEq)]
pub struct Harmony {
    pub offset: Rational,
    /// `None` only for "no chord".
    pub root: Option<ChordNote>,
    pub kind: ChordKind,
    /// The symbol as printed after the root (for showing it as written).
    pub text: String,
    pub bass: Option<ChordNote>,
    pub degrees: Vec<Degree>,
}
