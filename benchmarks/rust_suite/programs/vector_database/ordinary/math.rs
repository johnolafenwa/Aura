//! Integer arithmetic of the specification.

use std::fmt;

/// `a / b` rounded to the nearest integer, halves away from zero.
pub fn rounded_div(a: i64, b: i64) -> i64 {
    let size = (2 * a.abs() + b) / (2 * b);
    if a < 0 {
        -size
    } else {
        size
    }
}

/// An integer that prints with its last `places` digits after a point.
pub struct Fixed {
    pub value: i64,
    pub places: usize,
}

impl fmt::Display for Fixed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let unit = 10_u64.pow(self.places as u32);
        let size = self.value.unsigned_abs();
        let sign = if self.value < 0 { "-" } else { "" };
        write!(
            f,
            "{sign}{}.{:0places$}",
            size / unit,
            size % unit,
            places = self.places
        )
    }
}
