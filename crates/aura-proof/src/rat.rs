//! Exact rationals over `i128`. Every operation is checked: a result that
//! does not fit is `None`, and the engine then gives up on the query
//! rather than answer from a rounded number.

use std::cmp::Ordering;

/// A rational `num / den` in lowest terms, with `den > 0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rat {
    num: i128,
    den: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl Rat {
    pub const ZERO: Rat = Rat { num: 0, den: 1 };
    pub const ONE: Rat = Rat { num: 1, den: 1 };

    pub fn int(value: i128) -> Rat {
        Rat { num: value, den: 1 }
    }

    /// `num / den`, normalized. `None` for a zero denominator or when
    /// normalizing overflows (only `i128::MIN` can).
    pub fn new(num: i128, den: i128) -> Option<Rat> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den);
        let (mut num, mut den) = if g == 0 { (0, 1) } else { (num / g, den / g) };
        if den < 0 {
            num = num.checked_neg()?;
            den = den.checked_neg()?;
        }
        Some(Rat { num, den })
    }

    pub fn is_zero(self) -> bool {
        self.num == 0
    }

    pub fn is_int(self) -> bool {
        self.den == 1
    }

    pub fn signum(self) -> i128 {
        self.num.signum()
    }

    pub fn add(self, other: Rat) -> Option<Rat> {
        if self.den == 1 && other.den == 1 {
            return Some(Rat::int(self.num.checked_add(other.num)?));
        }
        let g = gcd(self.den, other.den);
        let left = self.num.checked_mul(other.den / g)?;
        let right = other.num.checked_mul(self.den / g)?;
        let den = (self.den / g).checked_mul(other.den)?;
        Rat::new(left.checked_add(right)?, den)
    }

    pub fn neg(self) -> Option<Rat> {
        Some(Rat {
            num: self.num.checked_neg()?,
            den: self.den,
        })
    }

    pub fn sub(self, other: Rat) -> Option<Rat> {
        self.add(other.neg()?)
    }

    pub fn mul(self, other: Rat) -> Option<Rat> {
        if self.num == 0 || other.num == 0 {
            return Some(Rat::ZERO);
        }
        // Cross-reduce first so the products stay small.
        let g1 = gcd(self.num, other.den);
        let g2 = gcd(other.num, self.den);
        let num = (self.num / g1).checked_mul(other.num / g2)?;
        let den = (self.den / g2).checked_mul(other.den / g1)?;
        Rat::new(num, den)
    }

    pub fn div(self, other: Rat) -> Option<Rat> {
        if other.num == 0 {
            return None;
        }
        self.mul(Rat::new(other.den, other.num)?)
    }

    /// The largest integer not above this rational.
    pub fn floor(self) -> i128 {
        self.num.div_euclid(self.den)
    }

    /// The smallest integer not below this rational.
    pub fn ceil(self) -> Option<i128> {
        let floor = self.floor();
        if self.is_int() {
            Some(floor)
        } else {
            floor.checked_add(1)
        }
    }
}

impl PartialOrd for Rat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.den == other.den {
            return self.num.cmp(&other.num);
        }
        // Compare a/b with c/d as a*d with c*b, widened through the
        // signs first so the common case needs no multiplication.
        match self.num.signum().cmp(&other.num.signum()) {
            Ordering::Equal => {}
            unequal => return unequal,
        }
        match (
            self.num.checked_mul(other.den),
            other.num.checked_mul(self.den),
        ) {
            (Some(left), Some(right)) => left.cmp(&right),
            // Too large to cross-multiply: compare the integer parts, then
            // the fractions, which are small.
            _ => {
                let (fl, fr) = (self.floor(), other.floor());
                if fl != fr {
                    return fl.cmp(&fr);
                }
                let left = Rat::new(self.num - fl * self.den, self.den).expect("fraction");
                let right = Rat::new(other.num - fr * other.den, other.den).expect("fraction");
                left.cmp(&right)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_stays_exact_and_normalized() {
        let a = Rat::new(1, 3).unwrap();
        let b = Rat::new(1, 6).unwrap();
        assert_eq!(a.add(b), Rat::new(1, 2));
        assert_eq!(a.sub(b), Rat::new(1, 6));
        assert_eq!(a.mul(b), Rat::new(1, 18));
        assert_eq!(a.div(b), Some(Rat::int(2)));
        assert_eq!(Rat::new(4, -6), Rat::new(-2, 3));
        assert_eq!(Rat::new(-7, 2).unwrap().floor(), -4);
        assert_eq!(Rat::new(-7, 2).unwrap().ceil(), Some(-3));
        assert_eq!(Rat::new(7, 2).unwrap().ceil(), Some(4));
        assert!(Rat::new(1, 0).is_none());
        assert!(Rat::int(1).div(Rat::ZERO).is_none());
    }

    #[test]
    fn overflow_is_reported_not_wrapped() {
        let big = Rat::int(i128::MAX);
        assert!(big.add(Rat::ONE).is_none());
        assert!(big.mul(Rat::int(2)).is_none());
        assert!(Rat::int(i128::MIN).neg().is_none());
    }

    #[test]
    fn comparison_handles_large_values() {
        let a = Rat::new(i128::MAX - 1, 3).unwrap();
        let b = Rat::new(i128::MAX - 2, 3).unwrap();
        assert!(a > b);
        assert!(Rat::new(-1, 2).unwrap() < Rat::new(1, 3).unwrap());
        assert!(Rat::new(1, 3).unwrap() < Rat::new(1, 2).unwrap());
    }
}
