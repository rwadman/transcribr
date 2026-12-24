use thiserror::Error;

use crate::attributes::{Key, Time};
use crate::heading::Heading;
use crate::measure::MeasureAttributes;
use crate::part::Part;

#[derive(Error, Debug)]
pub enum ScoreError {
    #[error("score has no parts")]
    NoParts,
    #[error(
        "part {part_index} ({part_name}) has {actual} measures, but part 0 has {expected}; \
         every part in a score must have the same measure count"
    )]
    MismatchedMeasureCount {
        part_index: usize,
        part_name: String,
        expected: usize,
        actual: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Score {
    parts: Vec<Part>,
    heading: Heading,
}

impl Score {
    pub fn new(parts: Vec<Part>) -> Result<Self, ScoreError> {
        let Some(first) = parts.first() else {
            return Err(ScoreError::NoParts);
        };
        let expected = first.measures().len();
        for (index, part) in parts.iter().enumerate().skip(1) {
            let actual = part.measures().len();
            if actual != expected {
                return Err(ScoreError::MismatchedMeasureCount {
                    part_index: index,
                    part_name: part.name().to_string(),
                    expected,
                    actual,
                });
            }
        }
        Ok(Score {
            parts,
            heading: Heading::default(),
        })
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The titles and credits.
    pub fn heading(&self) -> &Heading {
        &self.heading
    }

    pub fn with_heading(mut self, heading: Heading) -> Score {
        self.heading = heading;
        self
    }

    /// The same score with part `index` (if there is one) on another
    /// instrument; see [`Part::with_instrument`].
    pub fn with_instrument(
        mut self,
        index: usize,
        name: impl Into<String>,
        transpose: Option<crate::Transpose>,
    ) -> Score {
        if let Some(part) = self.parts.get_mut(index) {
            *part = part.clone().with_instrument(name, transpose);
        }
        self
    }

    /// The same score with part `index` (if there is one) sounding as
    /// `sound`; see [`Part::with_sound`].
    pub fn with_sound(mut self, index: usize, sound: Option<crate::Sound>) -> Score {
        if let Some(part) = self.parts.get_mut(index) {
            *part = part.clone().with_sound(sound);
        }
        self
    }

    pub fn measure_count(&self) -> usize {
        self.parts.first().map(|p| p.measures().len()).unwrap_or(0)
    }
}

/// Builds the always-valid skeleton described in the plan: the right
/// number of parts and measures, each measure a measure rest, with the
/// given key and time signature stated once on the first measure. Used
/// both for `transcribr --empty` and as the fallback when verification
/// of real output fails.
pub fn skeleton(
    part_names: &[String],
    measure_count: usize,
    key: Key,
    time: Time,
) -> Result<Score, ScoreError> {
    let length = time.measure_length();
    let parts = part_names
        .iter()
        .map(|name| {
            let builder = crate::PartBuilder::new();
            let measures = (0..measure_count)
                .map(|i| {
                    let attrs = if i == 0 {
                        MeasureAttributes {
                            clef: None,
                            key: Some(key),
                            time: Some(time),
                        }
                    } else {
                        MeasureAttributes::default()
                    };
                    crate::Measure::rest(length, attrs)
                })
                .collect();
            builder
                .finish(name.clone(), measures)
                .expect("a skeleton of measure rests has no spans to close")
        })
        .collect();
    Score::new(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rational;

    #[test]
    fn skeleton_has_requested_shape() {
        let names = vec![
            "Flute".to_string(),
            "Clarinet".to_string(),
            "Bassoon".to_string(),
        ];
        let score = skeleton(&names, 16, Key::c_major(), Time::new(4, 4).unwrap()).unwrap();
        assert_eq!(score.parts().len(), 3);
        assert_eq!(score.measure_count(), 16);
        for part in score.parts() {
            assert_eq!(part.measures().len(), 16);
        }
    }

    #[test]
    fn mismatched_measure_counts_rejected() {
        let a = {
            let b = crate::PartBuilder::new();
            b.finish(
                "A",
                vec![crate::Measure::rest(
                    Rational::WHOLE,
                    MeasureAttributes::default(),
                )],
            )
            .unwrap()
        };
        let c = {
            let b = crate::PartBuilder::new();
            b.finish(
                "B",
                vec![
                    crate::Measure::rest(Rational::WHOLE, MeasureAttributes::default()),
                    crate::Measure::rest(Rational::WHOLE, MeasureAttributes::default()),
                ],
            )
            .unwrap()
        };
        assert!(matches!(
            Score::new(vec![a, c]),
            Err(ScoreError::MismatchedMeasureCount { .. })
        ));
    }
}
