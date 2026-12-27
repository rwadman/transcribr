//! What is sung.

use crate::Rational;

/// A syllable sung on the note that starts at `offset` in its measure.
/// Whether it starts, goes on with or ends a word isn't said here, as it
/// follows from the one before it in its verse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lyric {
    pub offset: Rational,
    /// The line of text it is in, counting from 1 at the top.
    pub verse: u8,
    pub text: String,
    pub then: AfterSyllable,
}

/// What is printed between a syllable and the next one of its verse.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AfterSyllable {
    /// Nothing: the word ends.
    #[default]
    Space,
    /// A hyphen: the word goes on.
    Hyphen,
    /// A line, for as long as the word's last syllable is held.
    Extender,
}
