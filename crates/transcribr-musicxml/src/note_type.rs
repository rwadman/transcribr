use transcribr_ir::Rational;

/// The written note type (MusicXML `<type>` text) and augmentation dot
/// count for a duration — e.g. a dotted quarter is `("quarter", 1)`.
/// Returns `None` if `duration` cannot be written as a single plain note
/// (it would need a tie across two or more notes, which the sanitizer is
/// responsible for producing instead of ever handing to the writer).
pub fn type_and_dots(duration: Rational) -> Option<(&'static str, u8)> {
    const BASES: [(&str, i64, i64); 7] = [
        ("whole", 1, 1),
        ("half", 1, 2),
        ("quarter", 1, 4),
        ("eighth", 1, 8),
        ("16th", 1, 16),
        ("32nd", 1, 32),
        ("64th", 1, 64),
    ];
    for (name, num, den) in BASES {
        let base = Rational::new(num, den);
        for dots in 0u8..=2 {
            // k dots multiply the base by (2^(k+1) - 1) / 2^k.
            let factor_num = (1i64 << (dots + 1)) - 1;
            let factor_den = 1i64 << dots;
            if base.scaled(factor_num, factor_den) == duration {
                return Some((name, dots));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_quarter() {
        assert_eq!(type_and_dots(Rational::QUARTER), Some(("quarter", 0)));
    }

    #[test]
    fn dotted_half_is_three_quarters() {
        assert_eq!(type_and_dots(Rational::new(3, 4)), Some(("half", 1)));
    }

    #[test]
    fn double_dotted_quarter() {
        // 7/16 of a whole note = a quarter with two dots.
        assert_eq!(type_and_dots(Rational::new(7, 16)), Some(("quarter", 2)));
    }

    #[test]
    fn unrepresentable_duration_is_none() {
        // 5/8 needs a tie; no single note type covers it.
        assert_eq!(type_and_dots(Rational::new(5, 8)), None);
    }
}
