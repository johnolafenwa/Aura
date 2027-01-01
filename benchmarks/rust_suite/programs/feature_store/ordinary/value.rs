//! The types of values, their limits, and how they are read and written.

use crate::calendar;
use std::io::Write;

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
pub fn real_of(number: f64) -> Option<i64> {
    if number.is_nan() || number.abs() >= 1e12 {
        None
    } else {
        Some((number * 1e6 + 0.5).floor() as i64)
    }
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

/// Reads the text of an input, or gives `None` when it does not fit the type.
pub fn parse_value(text: &str, kind: Type) -> Option<Value> {
    let bytes = text.as_bytes();
    let number = match kind {
        Type::Str => return Some(Value::Text(text.to_string())),
        Type::Int => parse_int(bytes),
        Type::Dec => parse_dec(bytes),
        Type::Bool => match bytes {
            b"true" => Some(1),
            b"false" => Some(0),
            _ => None,
        },
        Type::Time => calendar::parse_time(bytes),
        Type::Real => None,
    };
    number.map(Value::Number)
}

pub fn write_number(out: &mut Vec<u8>, number: i64, kind: Type) {
    let (unit, digits) = match kind {
        Type::Dec => (10_000, 4),
        Type::Real => (1_000_000, 6),
        Type::Bool => {
            let word: &[u8] = if number != 0 { b"true" } else { b"false" };
            out.extend_from_slice(word);
            return;
        }
        Type::Time => return calendar::write_time(out, number),
        Type::Int | Type::Str => {
            write!(out, "{number}").expect("writing to memory");
            return;
        }
    };
    let sign = if number < 0 { "-" } else { "" };
    let size = number.unsigned_abs();
    write!(out, "{sign}{}.{:0digits$}", size / unit, size % unit).expect("writing to memory");
}

pub fn number_text(number: i64, kind: Type) -> String {
    let mut out = Vec::new();
    write_number(&mut out, number, kind);
    String::from_utf8(out).expect("numbers are ASCII")
}
