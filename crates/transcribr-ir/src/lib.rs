//! The score model. Every type here makes invalid states hard to
//! represent: durations are exact rationals, a measure's voices are
//! checked to sum to the measure length at construction, pitches are
//! range-checked, and ties/slurs/tuplets are spans with a start id and a
//! matching stop id rather than independent flags.

mod attributes;
mod direction;
mod event;
mod harmony;
mod heading;
mod lyric;
mod mark;
mod measure;
mod part;
mod pitch;
mod rational;
mod score;
mod span;
mod structure;

pub use attributes::{
    Clef, ClefError, ClefSign, Key, KeyError, Time, TimeError, TimeSymbol, Transpose,
};
pub use direction::{Direction, DirectionKind};
pub use event::{Event, NoteHead};
pub use harmony::{ChordKind, ChordNote, Degree, DegreeKind, Harmony};
pub use heading::{Heading, HeadingLine};
pub use lyric::{AfterSyllable, Lyric};
pub use mark::Mark;
pub use measure::{Measure, MeasureAttributes, MeasureError, Tuplet, Voice, VoiceError};
pub use part::{Part, PartBuilder, PartError, Sound};
pub use pitch::{Pitch, PitchError, Step};
pub use rational::Rational;
pub use score::{skeleton, Score, ScoreError};
pub use span::{SpanError, SpanId, SpanRegistry};
pub use structure::{BarStyle, Structure};
