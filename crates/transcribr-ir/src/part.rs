use thiserror::Error;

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
}

#[derive(Clone, Debug)]
pub struct Part {
    name: String,
    measures: Vec<Measure>,
}

impl Part {
    pub fn name(&self) -> &str {
        &self.name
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
        Ok(Part {
            name: name.into(),
            measures,
        })
    }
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

    #[test]
    fn plain_part_builds() {
        let builder = PartBuilder::new();
        let measures = vec![Measure::rest(Rational::WHOLE, MeasureAttributes::default())];
        let part = builder.finish("Flute", measures).unwrap();
        assert_eq!(part.name(), "Flute");
        assert_eq!(part.measures().len(), 1);
    }
}
