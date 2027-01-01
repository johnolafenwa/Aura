//! Numbers as counts of billionths, reals, and their text.

use crate::error::{Fault, Result};

/// Billionths in one.
pub const UNIT: i64 = 1_000_000_000;
/// The largest count of units, step, time and whole number.
pub const LIMIT: u64 = 1_000_000_000_000_000_000;

/// A number as a script writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    /// Digits alone, at most `LIMIT`.
    Whole(u64),
    /// Any other number, in units.
    Units(i64),
}

impl Number {
    /// The units of a value, where a whole number is at most 10^9.
    pub fn units(self) -> Result<i64> {
        match self {
            Number::Whole(n) if n > UNIT as u64 => Err(Fault::Range),
            Number::Whole(n) => Ok(n as i64 * UNIT),
            Number::Units(units) => Ok(units),
        }
    }

    pub fn real(self) -> f64 {
        match self {
            Number::Whole(n) => n as f64,
            Number::Units(units) => real(units),
        }
    }
}

fn digits(data: &[u8]) -> usize {
    data.iter().take_while(|b| b.is_ascii_digit()).count()
}

/// The length and the value of the number that `data` starts with.
pub fn scan_number(data: &[u8]) -> Option<(usize, Result<Number>)> {
    let whole = digits(data);
    if whole == 0 {
        return None;
    }
    let mut end = whole;
    let mut fraction: &[u8] = &[];
    if data.get(end) == Some(&b'.') {
        let n = digits(&data[end + 1..]);
        if n > 0 {
            fraction = &data[end + 1..end + 1 + n];
            end += 1 + n;
        }
    }
    let mut exponent = None;
    if matches!(data.get(end), Some(b'e' | b'E')) {
        let negative = data.get(end + 1) == Some(&b'-');
        let signed = negative || data.get(end + 1) == Some(&b'+');
        let start = end + 1 + usize::from(signed);
        let n = digits(&data[start..]);
        if n > 0 {
            exponent = Some((negative, &data[start..start + n]));
            end = start + n;
        }
    }
    let value = if fraction.is_empty() && exponent.is_none() {
        whole_value(&data[..whole]).map(Number::Whole)
    } else {
        units_value(&data[..whole], fraction, exponent).map(Number::Units)
    };
    Some((end, value))
}

/// The number that is all of `text`, with an optional `-`, in units.
pub fn signed_units(text: &str) -> Option<Result<i64>> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (length, value) = scan_number(digits.as_bytes())?;
    if length < digits.len() {
        return None;
    }
    let units = value.and_then(Number::units);
    Some(units.map(|units| if negative { -units } else { units }))
}

/// The value of digits that is at most `LIMIT`.
pub fn whole_value(digits: &[u8]) -> Result<u64> {
    let mut value = 0u64;
    for digit in digits {
        value = value * 10 + u64::from(digit - b'0');
        if value > LIMIT {
            return Err(Fault::Range);
        }
    }
    Ok(value)
}

/// The units of `whole.fraction` times ten to the exponent, which must be exact.
fn units_value(whole: &[u8], fraction: &[u8], exponent: Option<(bool, &[u8])>) -> Result<i64> {
    let mut power = 9 - fraction.len() as i64;
    if let Some((negative, digits)) = exponent {
        if digits.len() > 4 {
            return Err(Fault::Range);
        }
        let size = whole_value(digits)? as i64;
        power += if negative { -size } else { size };
    }
    let mut units = 0u64;
    // Zeros wait until a digit that is not zero follows them.
    let mut zeros = 0i64;
    for digit in whole.iter().chain(fraction) {
        if *digit == b'0' {
            zeros += 1;
            continue;
        }
        if units > 0 {
            units = times_ten(units, zeros + 1)?;
        }
        zeros = 0;
        units += u64::from(digit - b'0');
        if units > LIMIT {
            return Err(Fault::Range);
        }
    }
    if units == 0 {
        return Ok(0);
    }
    Ok(times_ten(units, zeros + power)? as i64)
}

/// `value` times ten to the `power`, at most `LIMIT`.
fn times_ten(value: u64, power: i64) -> Result<u64> {
    let scale = match power {
        0..=18 => 10u64.pow(power as u32),
        _ => return Err(Fault::Range),
    };
    match value.checked_mul(scale) {
        Some(scaled) if scaled <= LIMIT => Ok(scaled),
        _ => Err(Fault::Range),
    }
}

pub fn real(units: i64) -> f64 {
    units as f64 / 1e9
}

/// An exact sum of units as a real.
pub fn sum_real(sum: i128) -> f64 {
    sum as f64 / 1e9
}

/// Rounds to billionths, which hides how libraries differ in the last bit.
pub fn r9(x: f64) -> f64 {
    (x * 1e9).round_ties_even() / 1e9
}

/// A whole number of millionths.
pub fn millionths(x: f64) -> f64 {
    (x * 1e6).round_ties_even()
}

/// A real in units.
pub fn round_units(x: f64) -> i64 {
    (x * 1e9).round_ties_even() as i64
}

pub fn units_text(units: i64) -> String {
    let size = units.unsigned_abs();
    let (whole, part) = (size / UNIT as u64, size % UNIT as u64);
    let sign = if units < 0 { "-" } else { "" };
    if part == 0 {
        return format!("{sign}{whole}");
    }
    let text = format!("{sign}{whole}.{part:09}");
    text.trim_end_matches('0').to_string()
}

/// A real with at most `places` digits after the point, at least one of them possible.
fn fixed(x: f64, places: usize) -> String {
    let mut text = format!("{x:.places$}");
    let end = text.trim_end_matches('0').trim_end_matches('.').len();
    text.truncate(end);
    if text == "-0" {
        text.remove(0);
    }
    text
}

pub fn real_text(x: f64) -> String {
    fixed(x, 6)
}

/// The text of a coordinate in a chart.
pub fn place_text(x: f64) -> String {
    fixed(x, 2)
}
