//! The syllables of a part as MusicXML has them: each says whether it
//! starts, goes on with or ends a word.

use std::collections::BTreeSet;

use transcribr_ir::{AfterSyllable, Measure, Rational};

pub(crate) struct Syllable {
    pub voice: usize,
    pub offset: Rational,
    pub verse: u8,
    pub text: String,
    /// "single", "begin", "middle" or "end".
    pub syllabic: &'static str,
    pub extended: bool,
}

/// The syllables sung in each of `measures`, all those of a part.
pub(crate) fn syllables(measures: &[Measure]) -> Vec<Vec<Syllable>> {
    // The verses that are in the middle of a word.
    let mut open: BTreeSet<u8> = BTreeSet::new();
    measures
        .iter()
        .map(|measure| {
            let mut out = Vec::new();
            for lyric in measure.lyrics() {
                let Some(voice) = measure.voice_singing(lyric.offset) else {
                    continue;
                };
                let goes_on = lyric.then == AfterSyllable::Hyphen;
                let inside = if goes_on {
                    !open.insert(lyric.verse)
                } else {
                    open.remove(&lyric.verse)
                };
                out.push(Syllable {
                    voice,
                    offset: lyric.offset,
                    verse: lyric.verse,
                    text: lyric.text.clone(),
                    syllabic: match (inside, goes_on) {
                        (false, false) => "single",
                        (false, true) => "begin",
                        (true, true) => "middle",
                        (true, false) => "end",
                    },
                    extended: lyric.then == AfterSyllable::Extender,
                });
            }
            out
        })
        .collect()
}
