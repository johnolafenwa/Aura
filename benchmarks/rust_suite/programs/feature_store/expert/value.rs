//! The types of values, their limits, and how they are read and written.

use crate::calendar;
use crate::texts;

/// No number is above this in size.
pub const LIMIT: i64 = 1_000_000_000_000_000_000;
/// No number of an input is above this in size, in the units of its type.
pub const INPUT_LIMIT: i64 = 1_000_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Int,
    Dec,
    Real,
    Bool,
    Str,
    Time,
}

impl Type {
    pub fn code(self) -> u8 {
        match self {
            Type::Int => 1,
            Type::Dec => 2,
            Type::Real => 3,
            Type::Bool => 4,
            Type::Str => 5,
            Type::Time => 6,
        }
    }

    pub fn from_code(code: u8) -> Option<Type> {
        Some(match code {
            1 => Type::Int,
            2 => Type::Dec,
            3 => Type::Real,
            4 => Type::Bool,
            5 => Type::Str,
            6 => Type::Time,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Type::Int => "int",
            Type::Dec => "dec",
            Type::Real => "real",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Time => "time",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Type::Int | Type::Dec | Type::Real)
    }
}

/// A value that is not null. Its type is known from the place where it stands.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Value {
    Number(i64),
    Text(String),
}

/// Rounds a result of floating-point work to millionths.
#[inline(always)]
pub fn real_of(number: f64) -> Option<i64> {
    // A number that is not one is not below the limit either.
    if number.abs() < 1e12 {
        Some(floor(number * 1e6 + 0.5))
    } else {
        None
    }
}

/// The largest integer up to a number that is below 2^62 in size.
#[inline(always)]
fn floor(number: f64) -> i64 {
    // SAFETY: the number fits, and it is one.
    let toward_zero: i64 = unsafe { number.to_int_unchecked() };
    toward_zero - i64::from(toward_zero as f64 > number)
}

pub fn float_of(real: i64) -> f64 {
    real as f64 / 1e6
}

pub fn within_limit(number: i64) -> Option<i64> {
    (number.abs() <= LIMIT).then_some(number)
}

/// A number of type `from` as a `real`.
pub fn to_real(number: i64, from: Type) -> Option<i64> {
    match from {
        Type::Int => (number.abs() <= 1_000_000_000_000).then(|| number * 1_000_000),
        Type::Dec => (number.abs() <= 10_000_000_000_000_000).then(|| number * 100),
        _ => Some(number),
    }
}

/// Splits off the sign, which is an optional `-`.
fn split_sign(text: &[u8]) -> (i64, &[u8]) {
    match text {
        [b'-', rest @ ..] => (-1, rest),
        _ => (1, text),
    }
}

/// One or more digits as a number. It stops growing past the limit of inputs.
pub fn parse_digits(text: &[u8]) -> Option<i64> {
    if text.is_empty() {
        return None;
    }
    text.iter().try_fold(0, |number: i64, byte| {
        byte.is_ascii_digit()
            .then(|| (number * 10 + i64::from(byte - b'0')).min(INPUT_LIMIT * 10))
    })
}

/// Digits with an optional point and one to four digits, in ten-thousandths.
pub fn parse_decimal_digits(text: &[u8]) -> Option<i64> {
    let (whole, fraction) = match text.iter().position(|&byte| byte == b'.') {
        Some(point) => (&text[..point], &text[point + 1..]),
        None => (text, &b"0"[..]),
    };
    if fraction.len() > 4 {
        return None;
    }
    let scale = 10i64.pow(4 - fraction.len() as u32);
    Some(parse_digits(whole)? * 10_000 + parse_digits(fraction)? * scale)
}

fn parse_int(text: &[u8]) -> Option<i64> {
    let (sign, digits) = split_sign(text);
    parse_digits(digits)
        .filter(|&number| number <= INPUT_LIMIT)
        .map(|number| sign * number)
}

fn parse_dec(text: &[u8]) -> Option<i64> {
    let (sign, digits) = split_sign(text);
    parse_decimal_digits(digits)
        .filter(|&number| number <= INPUT_LIMIT)
        .map(|number| sign * number)
}

/// Reads the text of an input, or gives `None` when it does not fit the type. A `str`
/// becomes its number.
#[inline]
pub fn parse_value(text: &str, kind: Type) -> Option<i64> {
    let bytes = text.as_bytes();
    match kind {
        Type::Str => Some(texts::number(text)),
        Type::Int => match short_digits(bytes) {
            Some(number) => Some(number),
            None => parse_int(bytes),
        },
        Type::Dec => match short_decimal(bytes) {
            Some(number) => Some(number),
            None => parse_dec(bytes),
        },
        Type::Bool => match bytes {
            b"true" => Some(1),
            b"false" => Some(0),
            _ => None,
        },
        Type::Time => calendar::parse_time(bytes),
        Type::Real => None,
    }
}

const ZEROS: u64 = 0x3030_3030_3030_3030;

/// The number of 8 digits, the first one in the lowest byte. Gives `None` when one of
/// them is no digit.
#[inline]
fn eight_digits(digits: u64) -> Option<i64> {
    let values = digits ^ ZEROS;
    if (values | values.wrapping_add(0x0606_0606_0606_0606)) & 0xF0F0_F0F0_F0F0_F0F0 != 0 {
        return None;
    }
    let pairs = values.wrapping_mul(10).wrapping_add(values >> 8) & 0x00FF_00FF_00FF_00FF;
    let fours = pairs.wrapping_mul(100).wrapping_add(pairs >> 16) & 0x0000_FFFF_0000_FFFF;
    Some((fours.wrapping_mul(10_000).wrapping_add(fours >> 32) & 0xFFFF_FFFF) as i64)
}

/// Up to 8 bytes as a word, the first one in the lowest byte.
#[inline]
fn load(text: &[u8]) -> u64 {
    let size = text.len();
    let part = |at: usize| {
        let bytes = text[at..at + 4].try_into().expect("four bytes");
        u64::from(u32::from_le_bytes(bytes))
    };
    match size {
        4..=8 => part(0) | part(size - 4) << (8 * (size - 4)),
        _ => text
            .iter()
            .rev()
            .fold(0, |word, &byte| word << 8 | u64::from(byte)),
    }
}

/// Reads 1 to 8 digits. Gives `None` for everything else.
#[inline]
fn short_digits(text: &[u8]) -> Option<i64> {
    if !(1..=8).contains(&text.len()) {
        return None;
    }
    let missing = 8 * (8 - text.len() as u32);
    let zeros = ZEROS.checked_shr(64 - missing).unwrap_or(0);
    eight_digits(load(text) << missing | zeros)
}

/// Reads a decimal of at most 8 bytes with a point and digits on both sides of it.
/// Gives `None` for everything else.
#[inline]
fn short_decimal(text: &[u8]) -> Option<i64> {
    let size = text.len();
    if !(3..=8).contains(&size) {
        return None;
    }
    let word = load(text);
    let other = word ^ 0x2E2E_2E2E_2E2E_2E2E;
    let points = other.wrapping_sub(0x0101_0101_0101_0101) & !other & 0x8080_8080_8080_8080;
    if points == 0 {
        return None;
    }
    let point = points.trailing_zeros() as usize / 8;
    let digits = size - point - 1;
    if point == 0 || !(1..=4).contains(&digits) {
        return None;
    }
    let below = (1u64 << (8 * point)) - 1;
    let joined = word & below | word >> 8 & !below;
    let missing = 8 * (9 - size as u32);
    let number = eight_digits(joined << missing | ZEROS >> (64 - missing))?;
    const SCALES: [i64; 5] = [10_000, 1000, 100, 10, 1];
    Some(number * SCALES[digits])
}

static PAIRS: [[u8; 2]; 100] = {
    let mut pairs = [[0; 2]; 100];
    let mut number = 0;
    while number < 100 {
        pairs[number] = [b'0' + (number / 10) as u8, b'0' + (number % 10) as u8];
        number += 1;
    }
    pairs
};

/// The two digits of a number below 100.
pub fn pair(number: usize) -> [u8; 2] {
    PAIRS[number]
}

/// The 8 digits of a number below 10^8, the first one in the lowest byte, as numbers.
#[inline(always)]
fn split_digits(number: u64) -> u64 {
    let fours = (number / 10_000) | ((number % 10_000) << 32);
    let hundreds = (fours * 10_486) >> 20 & 0x0000_007F_0000_007F;
    let pairs = (fours - hundreds * 100) << 16 | hundreds;
    let tens = (pairs * 103) >> 10 & 0x000F_000F_000F_000F;
    (pairs - tens * 10) << 8 | tens
}

/// Adds the lowest `size` bytes of a word.
#[inline(always)]
fn push_word(out: &mut Vec<u8>, word: u64, size: usize) {
    debug_assert!(size <= 8);
    out.reserve(8);
    // SAFETY: there is room for 8 bytes.
    unsafe {
        let end = out.as_mut_ptr().add(out.len()).cast::<[u8; 8]>();
        end.write_unaligned(word.to_le_bytes());
        out.set_len(out.len() + size);
    }
}

#[inline(always)]
fn write_digits(out: &mut Vec<u8>, number: u64) {
    const PART: u64 = 100_000_000;
    if number >= PART {
        write_digits_of_large(out, number / PART);
        push_word(out, split_digits(number % PART) | ZEROS, 8);
    } else {
        let digits = split_digits(number);
        // The last digit stays when all are 0.
        let zeros = (digits | 1 << 56).trailing_zeros() & !7;
        push_word(out, (digits | ZEROS) >> zeros, 8 - zeros as usize / 8);
    }
}

#[cold]
fn write_digits_of_large(out: &mut Vec<u8>, number: u64) {
    write_digits(out, number);
}

#[inline]
pub fn write_number(out: &mut Vec<u8>, number: i64, kind: Type) {
    let size = number.unsigned_abs();
    match kind {
        Type::Bool => {
            let word: &[u8] = if number != 0 { b"true" } else { b"false" };
            return out.extend_from_slice(word);
        }
        Type::Time => return calendar::write_time(out, number),
        _ => {}
    }
    if number < 0 {
        out.push(b'-');
    }
    let point = u64::from(b'.');
    match kind {
        Type::Dec => {
            write_digits(out, size / 10_000);
            let digits = (split_digits(size % 10_000) | ZEROS) >> 32;
            push_word(out, point | digits << 8, 5);
        }
        Type::Real => {
            write_digits(out, size / 1_000_000);
            let digits = (split_digits(size % 1_000_000) | ZEROS) >> 16;
            push_word(out, point | digits << 8, 7);
        }
        _ => write_digits(out, size),
    }
}

pub fn number_text(number: i64, kind: Type) -> String {
    let mut out = Vec::new();
    write_number(&mut out, number, kind);
    String::from_utf8(out).expect("numbers are ASCII")
}
