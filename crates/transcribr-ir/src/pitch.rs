use thiserror::Error;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum PitchError {
    #[error("alter {0} out of range (-2..=2)")]
    AlterOutOfRange(i8),
    #[error("octave {0} out of range (0..=9)")]
    OctaveOutOfRange(i8),
}

/// Written pitch: step, alteration in semitones (double-flat..double-sharp),
/// and octave (MusicXML/scientific numbering, middle C = C4). No raw
/// strings: every value is range-checked at construction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pitch {
    step: Step,
    alter: i8,
    octave: i8,
}

impl Pitch {
    pub fn new(step: Step, alter: i8, octave: i8) -> Result<Self, PitchError> {
        if !(-2..=2).contains(&alter) {
            return Err(PitchError::AlterOutOfRange(alter));
        }
        if !(0..=9).contains(&octave) {
            return Err(PitchError::OctaveOutOfRange(octave));
        }
        Ok(Pitch {
            step,
            alter,
            octave,
        })
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn alter(&self) -> i8 {
        self.alter
    }

    pub fn octave(&self) -> i8 {
        self.octave
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_out_of_range_alter() {
        assert_eq!(
            Pitch::new(Step::C, 3, 4),
            Err(PitchError::AlterOutOfRange(3))
        );
    }

    #[test]
    fn rejects_out_of_range_octave() {
        assert_eq!(
            Pitch::new(Step::C, 0, 10),
            Err(PitchError::OctaveOutOfRange(10))
        );
    }

    #[test]
    fn accepts_middle_c() {
        assert!(Pitch::new(Step::C, 0, 4).is_ok());
    }
}
