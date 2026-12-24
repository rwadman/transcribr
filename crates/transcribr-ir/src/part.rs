use thiserror::Error;

use crate::attributes::Transpose;
use crate::measure::Measure;
use crate::span::{SpanError, SpanRegistry};

#[derive(Error, Debug)]
pub enum PartError {
    #[error("part has no measures")]
    NoMeasures,
    #[error("unclosed tie: {0}")]
    UnclosedTie(SpanError),
    #[error("unclosed slur: {0}")]
    UnclosedSlur(SpanError),
    #[error("unclosed tuplet: {0}")]
    UnclosedTuplet(SpanError),
    #[error(
        "measure {measure_index}: a multi-bar rest must span at least 2 measures, got {count}"
    )]
    MultiRestTooShort { measure_index: usize, count: u32 },
    #[error("measure {measure_index}: multi-bar rest of {count} runs past the end of the part")]
    MultiRestOverrun { measure_index: usize, count: u32 },
    #[error("measure {measure_index} is covered by a multi-bar rest but is not a measure rest, or starts another multi-bar rest")]
    MultiRestCoversContent { measure_index: usize },
}

/// What a part sounds like, for the program that opens the score to pick
/// the same instrument: by its name alone, it may take another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    /// MusicXML's name for it ("wind.reed.saxophone.alto").
    pub id: String,
    /// The instrument, whatever the part is called.
    pub instrument: String,
    /// What the part is called from its second line on ("A. Sax. 1").
    pub short_name: String,
}

impl Sound {
    /// Its notes are drums and cymbals rather than pitches.
    pub fn is_drums(&self) -> bool {
        self.id.starts_with("drum.")
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    name: String,
    transpose: Option<Transpose>,
    sound: Option<Sound>,
    measures: Vec<Measure>,
}

impl Part {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `None` for an instrument written at concert pitch.
    pub fn transpose(&self) -> Option<Transpose> {
        self.transpose
    }

    /// The same part, played on another instrument.
    pub fn with_instrument(
        mut self,
        name: impl Into<String>,
        transpose: Option<Transpose>,
    ) -> Part {
        self.name = name.into();
        self.transpose = transpose;
        self
    }

    /// `None` if it isn't known.
    pub fn sound(&self) -> Option<&Sound> {
        self.sound.as_ref()
    }

    pub fn with_sound(mut self, sound: Option<Sound>) -> Part {
        self.sound = sound;
        self
    }

    pub fn measures(&self) -> &[Measure] {
        &self.measures
    }
}

/// Builds one part. Owns the tie, slur, and tuplet span registries for
/// that part — ties, slurs and tuplets never cross a part boundary, so
/// the registries live and get checked here. [`PartBuilder::finish`]
/// refuses to produce a `Part` while any of them has an unclosed span.
#[derive(Default)]
pub struct PartBuilder {
    pub ties: SpanRegistry,
    pub slurs: SpanRegistry,
    pub tuplets: SpanRegistry,
}

impl PartBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn finish(
        self,
        name: impl Into<String>,
        measures: Vec<Measure>,
    ) -> Result<Part, PartError> {
        if measures.is_empty() {
            return Err(PartError::NoMeasures);
        }
        self.ties.finish().map_err(PartError::UnclosedTie)?;
        self.slurs.finish().map_err(PartError::UnclosedSlur)?;
        self.tuplets.finish().map_err(PartError::UnclosedTuplet)?;
        check_multi_rests(&measures)?;
        Ok(Part {
            name: name.into(),
            transpose: None,
            sound: None,
            measures,
        })
    }
}

/// A multi-bar rest is a span over whole measures: its count must stay
/// inside the part, and every measure it covers must be a plain measure
/// rest that doesn't start a multi-bar rest of its own.
fn check_multi_rests(measures: &[Measure]) -> Result<(), PartError> {
    let mut index = 0;
    while index < measures.len() {
        let Some(count) = measures[index].multi_rest() else {
            index += 1;
            continue;
        };
        if count < 2 {
            return Err(PartError::MultiRestTooShort {
                measure_index: index,
                count,
            });
        }
        let end = index + count as usize;
        if end > measures.len() {
            return Err(PartError::MultiRestOverrun {
                measure_index: index,
                count,
            });
        }
        if !measures[index].is_measure_rest() {
            return Err(PartError::MultiRestCoversContent {
                measure_index: index,
            });
        }
        for (covered, measure) in measures.iter().enumerate().take(end).skip(index + 1) {
            if !measure.is_measure_rest() || measure.multi_rest().is_some() {
                return Err(PartError::MultiRestCoversContent {
                    measure_index: covered,
                });
            }
        }
        index = end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::MeasureAttributes;
    use crate::Rational;

    #[test]
    fn empty_measures_rejected() {
        let builder = PartBuilder::new();
        assert!(matches!(
            builder.finish("Flute", vec![]),
            Err(PartError::NoMeasures)
        ));
    }

    #[test]
    fn unclosed_tie_is_rejected() {
        let mut builder = PartBuilder::new();
        let _tie = builder.ties.open();
        let measures = vec![Measure::rest(Rational::WHOLE, MeasureAttributes::default())];
        assert!(matches!(
            builder.finish("Flute", measures),
            Err(PartError::UnclosedTie(_))
        ));
    }

    fn rests(n: usize) -> Vec<Measure> {
        (0..n)
            .map(|_| Measure::rest(Rational::WHOLE, MeasureAttributes::default()))
            .collect()
    }

    #[test]
    fn multi_rest_inside_part_is_accepted() {
        let mut measures = rests(5);
        measures[1] = measures[1].clone().with_multi_rest(3);
        assert!(PartBuilder::new().finish("Tpt", measures).is_ok());
    }

    #[test]
    fn multi_rest_overrun_is_rejected() {
        let mut measures = rests(3);
        measures[1] = measures[1].clone().with_multi_rest(3);
        assert!(matches!(
            PartBuilder::new().finish("Tpt", measures),
            Err(PartError::MultiRestOverrun { .. })
        ));
    }

    #[test]
    fn nested_multi_rest_is_rejected() {
        let mut measures = rests(6);
        measures[0] = measures[0].clone().with_multi_rest(4);
        measures[2] = measures[2].clone().with_multi_rest(2);
        assert!(matches!(
            PartBuilder::new().finish("Tpt", measures),
            Err(PartError::MultiRestCoversContent { measure_index: 2 })
        ));
    }

    #[test]
    fn plain_part_builds() {
        let builder = PartBuilder::new();
        let measures = vec![Measure::rest(Rational::WHOLE, MeasureAttributes::default())];
        let part = builder.finish("Flute", measures).unwrap();
        assert_eq!(part.name(), "Flute");
        assert_eq!(part.measures().len(), 1);
    }
}
