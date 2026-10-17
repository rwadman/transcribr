use thiserror::Error;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClefSign {
    G,
    F,
    C,
    Percussion,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Clef {
    sign: ClefSign,
    /// Staff line the sign sits on, counted from the bottom (1..=5).
    line: u8,
    /// Octave displacement written above/below the sign (e.g. -1 for a
    /// treble-8-down clef used by tenor voice parts).
    octave_change: i8,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum ClefError {
    #[error("clef line {0} out of range (1..=5)")]
    LineOutOfRange(u8),
}

impl Clef {
    pub fn new(sign: ClefSign, line: u8, octave_change: i8) -> Result<Self, ClefError> {
        if !(1..=5).contains(&line) {
            return Err(ClefError::LineOutOfRange(line));
        }
        Ok(Clef {
            sign,
            line,
            octave_change,
        })
    }

    pub fn treble() -> Self {
        Clef {
            sign: ClefSign::G,
            line: 2,
            octave_change: 0,
        }
    }

    pub fn bass() -> Self {
        Clef {
            sign: ClefSign::F,
            line: 4,
            octave_change: 0,
        }
    }

    pub fn alto() -> Self {
        Clef {
            sign: ClefSign::C,
            line: 3,
            octave_change: 0,
        }
    }

    pub fn percussion() -> Self {
        Clef {
            sign: ClefSign::Percussion,
            line: 3,
            octave_change: 0,
        }
    }

    pub fn sign(&self) -> ClefSign {
        self.sign
    }

    pub fn line(&self) -> u8 {
        self.line
    }

    pub fn octave_change(&self) -> i8 {
        self.octave_change
    }
}

/// A key signature on the circle of fifths: negative is flats, positive is
/// sharps, 0 is C major / A minor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    fifths: i8,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum KeyError {
    #[error("key signature fifths {0} out of range (-7..=7)")]
    FifthsOutOfRange(i8),
}

impl Key {
    pub fn new(fifths: i8) -> Result<Self, KeyError> {
        if !(-7..=7).contains(&fifths) {
            return Err(KeyError::FifthsOutOfRange(fifths));
        }
        Ok(Key { fifths })
    }

    pub fn c_major() -> Self {
        Key { fifths: 0 }
    }

    pub fn fifths(&self) -> i8 {
        self.fifths
    }
}

/// A time signature as the written numerator/denominator. `Common` and
/// `Cut` keep their symbol distinct from a plain 4/4 or 2/2 for display,
/// but carry the same beat math.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeSymbol {
    Normal,
    Common,
    Cut,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Time {
    beats: u8,
    beat_type: u8,
    symbol: TimeSymbol,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum TimeError {
    #[error("time signature beats {0} must be nonzero")]
    ZeroBeats(u8),
    #[error("time signature beat type {0} must be a power of two (1, 2, 4, 8, 16, 32)")]
    InvalidBeatType(u8),
}

impl Time {
    pub fn new(beats: u8, beat_type: u8) -> Result<Self, TimeError> {
        if beats == 0 {
            return Err(TimeError::ZeroBeats(beats));
        }
        if !matches!(beat_type, 1 | 2 | 4 | 8 | 16 | 32) {
            return Err(TimeError::InvalidBeatType(beat_type));
        }
        Ok(Time {
            beats,
            beat_type,
            symbol: TimeSymbol::Normal,
        })
    }

    pub fn common() -> Self {
        Time {
            beats: 4,
            beat_type: 4,
            symbol: TimeSymbol::Common,
        }
    }

    pub fn cut() -> Self {
        Time {
            beats: 2,
            beat_type: 2,
            symbol: TimeSymbol::Cut,
        }
    }

    pub fn beats(&self) -> u8 {
        self.beats
    }

    pub fn beat_type(&self) -> u8 {
        self.beat_type
    }

    pub fn symbol(&self) -> TimeSymbol {
        self.symbol
    }

    /// The length of one measure in this time signature, as a fraction of
    /// a whole note.
    pub fn measure_length(&self) -> crate::Rational {
        crate::Rational::new(self.beats as i64, self.beat_type as i64)
    }
}

/// How a transposing instrument's written notes sound (MusicXML
/// `<transpose>`): `diatonic` steps and `chromatic` semitones within an
/// octave, plus `octave_change` octaves, from written to sounding. A
/// B♭ tenor saxophone sounds a major ninth lower: -1, -2 and -1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transpose {
    pub diatonic: i8,
    pub chromatic: i8,
    pub octave_change: i8,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rational;

    #[test]
    fn four_four_is_one_whole_note() {
        assert_eq!(Time::new(4, 4).unwrap().measure_length(), Rational::WHOLE);
    }

    #[test]
    fn six_eight_measure_length() {
        assert_eq!(
            Time::new(6, 8).unwrap().measure_length(),
            Rational::new(6, 8)
        );
    }

    #[test]
    fn rejects_non_power_of_two_beat_type() {
        assert!(Time::new(4, 3).is_err());
    }

    #[test]
    fn rejects_out_of_range_key() {
        assert!(Key::new(8).is_err());
    }
}
