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
}

impl Heading {
    pub fn is_empty(&self) -> bool {
        *self == Heading::default()
    }
}
