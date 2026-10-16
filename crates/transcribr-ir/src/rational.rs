use std::fmt;
use std::ops::{Add, Sub};

/// An exact fraction of a whole note. Never a float: durations must add up
/// exactly, and floats would make that comparison unreliable.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rational {
    num: i64,
    den: i64,
}

impl Rational {
    pub const ZERO: Rational = Rational { num: 0, den: 1 };
    pub const WHOLE: Rational = Rational { num: 1, den: 1 };
    pub const HALF: Rational = Rational { num: 1, den: 2 };
    pub const QUARTER: Rational = Rational { num: 1, den: 4 };
    pub const EIGHTH: Rational = Rational { num: 1, den: 8 };
    pub const SIXTEENTH: Rational = Rational { num: 1, den: 16 };

    /// Panics on a zero denominator: that is a programmer error at every
    /// call site in this codebase, never a value derived from input data.
    pub fn new(num: i64, den: i64) -> Self {
        assert!(den != 0, "Rational denominator must not be zero");
        let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = gcd(num.abs(), den).max(1);
        Rational {
            num: num / g,
            den: den / g,
        }
    }

    pub fn whole(n: i64) -> Self {
        Rational::new(n, 1)
    }

    pub fn num(&self) -> i64 {
        self.num
    }

    pub fn den(&self) -> i64 {
        self.den
    }

    pub fn is_zero(&self) -> bool {
        self.num == 0
    }

    pub fn is_positive(&self) -> bool {
        self.num > 0
    }

    /// The duration lengthened by half its value, as a dot does.
    pub fn dotted(self) -> Self {
        self + Rational::new(self.num, self.den * 2)
    }

    /// `self` scaled by `num/den`, as a tuplet ratio does (e.g. 2/3 for a
    /// triplet eighth derived from a plain eighth).
    pub fn scaled(self, num: i64, den: i64) -> Self {
        Rational::new(self.num * num, self.den * den)
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

// Not derived: a derived Ord would compare numerators first and claim 1/2 > 1/1.
impl Ord for Rational {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.num as i128 * other.den as i128).cmp(&(other.num as i128 * self.den as i128))
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Add for Rational {
    type Output = Rational;
    fn add(self, other: Rational) -> Rational {
        Rational::new(
            self.num * other.den + other.num * self.den,
            self.den * other.den,
        )
    }
}

impl Sub for Rational {
    type Output = Rational;
    fn sub(self, other: Rational) -> Rational {
        Rational::new(
            self.num * other.den - other.num * self.den,
            self.den * other.den,
        )
    }
}

impl fmt::Debug for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_on_construction() {
        assert_eq!(Rational::new(2, 4), Rational::new(1, 2));
    }

    #[test]
    fn normalizes_negative_denominator() {
        assert_eq!(Rational::new(1, -2), Rational::new(-1, 2));
    }

    #[test]
    fn addition_is_exact() {
        let sum = Rational::QUARTER + Rational::QUARTER + Rational::HALF;
        assert_eq!(sum, Rational::WHOLE);
    }

    #[test]
    fn orders_by_value() {
        assert!(Rational::HALF < Rational::WHOLE);
        assert!(Rational::new(3, 4) > Rational::new(2, 3));
        assert!(Rational::new(-1, 2) < Rational::ZERO);
    }

    #[test]
    fn dotted_quarter_is_three_eighths() {
        assert_eq!(Rational::QUARTER.dotted(), Rational::new(3, 8));
    }

    #[test]
    fn triplet_eighth_scaling() {
        // Three triplet eighths fill one quarter.
        let triplet_eighth = Rational::EIGHTH.scaled(2, 3);
        let sum = triplet_eighth + triplet_eighth + triplet_eighth;
        assert_eq!(sum, Rational::QUARTER);
    }
}
