use serde::{Deserialize, Serialize};

/// What is printed over the music: what the piece is called, who made it
/// and which part this is. `None` for what isn't there or wasn't read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Heading {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    /// Who wrote the words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyricist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arranger: Option<String>,
    /// The part's name as printed ("Alto Sax 1").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The lines of text all this was read from, where they are on the page.
    /// Not known for scores read before they were kept.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<HeadingLine>,
}

/// A line of text as printed ("Music by A. Bee"), and its box in the page's
/// pixels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadingLine {
    pub text: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Heading {
    pub fn is_empty(&self) -> bool {
        *self == Heading::default()
    }
}
