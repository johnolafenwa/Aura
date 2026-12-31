//! Bounds for loops over a square grid. A bound is a quadratic in the
//! width n. Keeping n symbolic preserves cancellation in e.g. the last
//! index of an interior row, (n - 2) * n + n - 2 + n + 1 == n² - 1.
//! Each operation has to fit, even if a later one would cancel it.

use aura_runtime::native_runtime::{GRID_MAX_VALUE, GRID_MAX_WIDTH, GRID_MIN_WIDTH};

/// Coefficients in increasing degree. Arithmetic on the coefficients
/// itself must fit. A failed comparison or calculation declines the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bound([i64; 3]);

impl Bound {
    const ZERO: Self = Self([0; 3]);

    fn le(self, other: Self) -> bool {
        // Expand other - self at n = GRID_MIN_WIDTH + t. If all
        // coefficients are nonnegative, so is the result for every t >= 0.
        let [x, y, z] = self.0.map(i128::from);
        let [a, b, c] = other.0.map(i128::from);
        let n = i128::from(GRID_MIN_WIDTH);
        c >= z && b - y + 2 * (c - z) * n >= 0 && a - x + (b - y + (c - z) * n) * n >= 0
    }

    fn fits(self) -> bool {
        // A sum of absolute terms bounds the value over the entire
        // interval. Even three i64 coefficients at n = 2^24 fit in i128.
        let [a, b, c] = self.0.map(|v| i128::from(v).abs());
        let n = i128::from(GRID_MAX_WIDTH);
        a + (b + c * n) * n <= i128::from(i64::MAX)
    }

    fn add(self, other: Self) -> Option<Self> {
        let [a, b, c] = self.0;
        let [x, y, z] = other.0;
        Some(Self([
            a.checked_add(x)?,
            b.checked_add(y)?,
            c.checked_add(z)?,
        ]))
    }

    fn neg(self) -> Option<Self> {
        let [a, b, c] = self.0;
        Some(Self([a.checked_neg()?, b.checked_neg()?, c.checked_neg()?]))
    }

    fn mul(self, other: Self) -> Option<Self> {
        let mut result = [0i64; 3];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in other.0.iter().enumerate() {
                if *a != 0 && *b != 0 {
                    let term = result.get_mut(i + j)?;
                    *term = term.checked_add(a.checked_mul(*b)?)?;
                }
            }
        }
        Some(Self(result))
    }

    fn ordered(self, other: Self) -> Option<(Self, Self)> {
        if self.le(other) {
            Some((self, other))
        } else if other.le(self) {
            Some((other, self))
        } else {
            None
        }
    }
}

/// Inclusive bounds. Operations either establish an interval that fits
/// int64 for every accepted width and input, or return None.
#[derive(Clone, Copy, Debug)]
pub(super) struct Range(Bound, Bound);

impl Range {
    pub(super) const WIDTH: Self = Self(Bound([0, 1, 0]), Bound([0, 1, 0]));
    pub(super) const INPUT: Self = Self(Bound::ZERO, Bound([GRID_MAX_VALUE, 0, 0]));

    pub(super) const fn literal(n: i64) -> Self {
        let b = Bound([n, 0, 0]);
        Self(b, b)
    }

    fn checked(lo: Bound, hi: Bound) -> Option<Self> {
        (lo.fits() && hi.fits()).then_some(Self(lo, hi))
    }

    pub(super) fn axis(start: i64, inset: i64) -> Option<Self> {
        if start < 0 || inset < 0 || start.checked_add(inset)? >= GRID_MIN_WIDTH {
            return None;
        }
        Self::checked(Bound([start, 0, 0]), Bound([-inset - 1, 1, 0]))
    }

    pub(super) fn constant(self) -> Option<i64> {
        match self.0 .0 {
            [c, 0, 0] if self.0 == self.1 => Some(c),
            _ => None,
        }
    }

    /// The loop's exclusive end must be n minus a constant.
    pub(super) fn inset(self) -> Option<i64> {
        match self.0 .0 {
            [c, 1, 0] if self.0 == self.1 => c.checked_neg(),
            _ => None,
        }
    }

    pub(super) fn is_index(self) -> bool {
        Bound::ZERO.le(self.0) && self.1.le(Bound([-1, 0, 1]))
    }

    pub(super) fn add(self, rhs: Self) -> Option<Self> {
        Self::checked(self.0.add(rhs.0)?, self.1.add(rhs.1)?)
    }

    pub(super) fn sub(self, rhs: Self) -> Option<Self> {
        Self::checked(self.0.add(rhs.1.neg()?)?, self.1.add(rhs.0.neg()?)?)
    }

    pub(super) fn mul(self, rhs: Self) -> Option<Self> {
        // A product takes its extrema at the corners of the rectangle.
        let mut lo = self.0.mul(rhs.0)?;
        let mut hi = lo;
        for (a, b) in [(self.0, rhs.1), (self.1, rhs.0), (self.1, rhs.1)] {
            let term = a.mul(b)?;
            lo = lo.ordered(term)?.0;
            hi = hi.ordered(term)?.1;
        }
        Self::checked(lo, hi)
    }

    pub(super) fn div(self, rhs: Self) -> Option<Self> {
        // Only nonnegative dividends and positive constant divisors.
        (Bound::ZERO.le(self.0) && rhs.constant()? > 0).then_some(Self(Bound::ZERO, self.1))
    }

    pub(super) fn clamp_pair(self, rhs: Self, min: bool) -> Option<Self> {
        let pick = |(a, b)| if min { a } else { b };
        Some(Self(
            pick(self.0.ordered(rhs.0)?),
            pick(self.1.ordered(rhs.1)?),
        ))
    }

    pub(super) fn abs(self) -> Option<Self> {
        Self::checked(Bound::ZERO, self.0.neg()?.ordered(self.1)?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int64_grid_checks_both_ends_of_a_symbolic_window() {
        let interior = Range::axis(1, 1).unwrap();
        let row = interior.mul(Range::WIDTH).unwrap();
        let cell = row.add(interior).unwrap();
        let first = cell
            .sub(Range::WIDTH)
            .unwrap()
            .sub(Range::literal(1))
            .unwrap();
        let last = cell
            .add(Range::WIDTH)
            .unwrap()
            .add(Range::literal(1))
            .unwrap();
        assert!(first.is_index() && last.is_index());
        assert!(!first.sub(Range::literal(1)).unwrap().is_index());
        assert!(!last.add(Range::literal(1)).unwrap().is_index());
        assert!(!Range::axis(0, 0)
            .unwrap()
            .sub(Range::literal(1))
            .unwrap()
            .is_index());
        assert!(Range::axis(-1, 0).is_none());
        assert!(Range::axis(0, -1).is_none());
    }

    #[test]
    fn int64_grid_rejects_unproved_products_and_overflowing_intermediates() {
        let area = Range::WIDTH.mul(Range::WIDTH).unwrap();
        assert!(!area.is_index());
        assert!(area.mul(Range::WIDTH).is_none());
        assert!(area.add(Range::literal(i64::MAX)).is_none());
        assert!(Range::INPUT.mul(Range::literal(i64::MAX)).is_none());
        assert!(Range::literal(i64::MIN).abs().is_none());
        assert!(!Bound([16, -8, 1]).le(Bound([0, 0, 0])));
        // At both endpoints n² - 10n + 22 is positive, but at 5
        // it is negative. Endpoint samples are not an ordering proof.
        assert!(!Bound([0, 0, 0]).le(Bound([22, -10, 1])));
    }
}
