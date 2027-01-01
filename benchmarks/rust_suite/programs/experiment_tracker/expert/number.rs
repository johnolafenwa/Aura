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
    if let Some(units) = short_units(text.as_bytes()) {
        return Some(Ok(units));
    }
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

/// The same for the usual numbers: up to nine digits, and up to nine more after a point.
fn short_units(text: &[u8]) -> Option<i64> {
    let (negative, digits) = match text {
        [b'-', digits @ ..] => (true, digits),
        digits => (false, digits),
    };
    let (mut value, mut point) = (0i64, None);
    if digits.len() > 19 {
        return None;
    }
    for (i, byte) in digits.iter().enumerate() {
        match byte {
            b'0'..=b'9' => value = value * 10 + i64::from(byte - b'0'),
            b'.' if point.is_none() => point = Some(i),
            _ => return None,
        }
    }
    let whole = point.unwrap_or(digits.len());
    let places = point.map_or(0, |point| digits.len() - point - 1);
    if !(1..=9).contains(&whole) || places > 9 || point.is_some() && places == 0 {
        return None;
    }
    let units = value * 10i64.pow(9 - places as u32);
    Some(if negative { -units } else { units })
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

pub fn push_whole(out: &mut String, n: u64) {
    out.push_str(itoa::Buffer::new().format(n));
}

/// Adds a point and the `places` digits of `fraction`, without the zeros at their end.
fn push_fraction(out: &mut String, mut fraction: u64, mut places: usize) {
    if fraction == 0 {
        return;
    }
    while fraction.is_multiple_of(10) {
        fraction /= 10;
        places -= 1;
    }
    let mut text = [b'0'; 10];
    text[0] = b'.';
    for byte in text[1..=places].iter_mut().rev() {
        *byte += (fraction % 10) as u8;
        fraction /= 10;
    }
    out.extend(text[..=places].iter().map(|byte| char::from(*byte)));
}

pub fn push_units(out: &mut String, units: i64) {
    let size = units.unsigned_abs();
    if units < 0 {
        out.push('-');
    }
    push_whole(out, size / UNIT as u64);
    push_fraction(out, size % UNIT as u64, 9);
}

pub fn units_text(units: i64) -> String {
    let mut out = String::new();
    push_units(&mut out, units);
    out
}

/// Adds a real with at most `places` digits after the point.
fn push_fixed(out: &mut String, x: f64, places: usize) {
    let bits = x.to_bits();
    let exponent = (bits >> 52 & 0x7ff) as i32 - 1075;
    // Below 2^-60, so nothing is left of it. This is also zero.
    if exponent < -113 {
        out.push('0');
        return;
    }
    let scale = 10u64.pow(places as u32);
    if exponent < 0 {
        // The value times `scale` is this product divided by a power of two.
        let product = u128::from(bits & ((1 << 52) - 1) | 1 << 52) * u128::from(scale);
        let half = 1u128 << (-exponent - 1);
        let (mut whole, rest) = (product >> -exponent, product & (2 * half - 1));
        if rest > half || rest == half && whole & 1 == 1 {
            whole += 1;
        }
        if let Ok(whole) = u64::try_from(whole) {
            if x < 0.0 && whole > 0 {
                out.push('-');
            }
            push_whole(out, whole / scale);
            push_fraction(out, whole % scale, places);
            return;
        }
    }
    let text = format!("{x:.places$}");
    out.push_str(text.trim_end_matches('0').trim_end_matches('.'));
}

pub fn push_real(out: &mut String, x: f64) {
    push_fixed(out, x, 6);
}

/// Adds a coordinate of a chart.
pub fn push_place(out: &mut String, x: f64) {
    push_fixed(out, x, 2);
}

pub fn real_text(x: f64) -> String {
    let mut out = String::new();
    push_real(&mut out, x);
    out
}
