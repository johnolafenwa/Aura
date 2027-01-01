//! Values, their order, and arithmetic. A value is `Copy`; its text borrows.

use std::cmp::Ordering;

use bumpalo::Bump;

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Integer,
    Decimal,
    Text,
}

/// A decimal is held as a count of hundredths. Text is bytes, so that a
/// damaged file cannot break an invariant of `str`.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Null,
    Integer(i64),
    Decimal(i64),
    Text(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl<'a> Value<'a> {
    #[inline]
    pub fn from_truth(truth: Option<bool>) -> Value<'a> {
        match truth {
            Some(truth) => Value::Integer(truth as i64),
            None => Value::Null,
        }
    }

    #[inline]
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    #[inline]
    pub fn truth(&self) -> Result<Option<bool>> {
        match self {
            Value::Null => Ok(None),
            Value::Integer(n) | Value::Decimal(n) => Ok(Some(*n != 0)),
            Value::Text(_) => Err(Error::Type),
        }
    }

    pub fn negate(self) -> Result<Value<'a>> {
        match self {
            Value::Null => Ok(Value::Null),
            Value::Integer(n) => n.checked_neg().map(Value::Integer).ok_or(Error::Overflow),
            Value::Decimal(n) => n.checked_neg().map(Value::Decimal).ok_or(Error::Overflow),
            Value::Text(_) => Err(Error::Type),
        }
    }

    pub fn absolute(self) -> Result<Value<'a>> {
        match self {
            Value::Integer(n) | Value::Decimal(n) if n < 0 => self.negate(),
            Value::Text(_) => Err(Error::Type),
            _ => Ok(self),
        }
    }

    #[inline]
    pub fn arithmetic(op: Arithmetic, left: Value<'a>, right: Value<'a>) -> Result<Value<'a>> {
        match (left, right) {
            (Value::Integer(a), Value::Integer(b)) => integer_arithmetic(op, a, b),
            (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
            (Value::Text(_), _) | (_, Value::Text(_)) => Err(Error::Type),
            _ => decimal_arithmetic(op, left.hundredths()?, right.hundredths()?),
        }
    }

    #[inline]
    pub fn hundredths(self) -> Result<i64> {
        match self {
            Value::Integer(n) => n.checked_mul(100).ok_or(Error::Overflow),
            Value::Decimal(n) => Ok(n),
            _ => Err(Error::Type),
        }
    }

    /// Converts a value to a column's type for storage.
    #[inline]
    pub fn store_as(self, ty: Type) -> Result<Value<'a>> {
        match (self, ty) {
            (Value::Null, _)
            | (Value::Integer(_), Type::Integer)
            | (Value::Decimal(_), Type::Decimal)
            | (Value::Text(_), Type::Text) => Ok(self),
            (Value::Integer(n), Type::Decimal) => n
                .checked_mul(100)
                .map(Value::Decimal)
                .ok_or(Error::Overflow),
            (Value::Decimal(n), Type::Integer) if n % 100 == 0 => Ok(Value::Integer(n / 100)),
            _ => Err(Error::Type),
        }
    }

    pub fn cast(self, ty: Type, arena: &'a Bump) -> Result<Value<'a>> {
        match (self, ty) {
            (Value::Null, _)
            | (Value::Text(_), Type::Text)
            | (Value::Integer(_), Type::Integer) => Ok(self),
            (_, Type::Text) => {
                let mut text = bumpalo::collections::Vec::new_in(arena);
                self.print(&mut text);
                Ok(Value::Text(text.into_bump_slice()))
            }
            (Value::Text(s), Type::Integer) => parse_number(s, 0).map(Value::Integer),
            (Value::Text(s), Type::Decimal) => parse_number(s, 2).map(Value::Decimal),
            (Value::Decimal(n), Type::Integer) => Ok(Value::Integer(n / 100)),
            (_, Type::Decimal) => self.hundredths().map(Value::Decimal),
        }
    }

    /// Appends the printed form.
    pub fn print(&self, out: &mut impl Output) {
        match self {
            Value::Null => out.append(b"NULL"),
            Value::Integer(n) => print_integer(*n, out),
            Value::Decimal(n) => {
                if *n < 0 {
                    out.append(b"-");
                }
                let magnitude = n.unsigned_abs();
                print_unsigned(magnitude / 100, out);
                let cents = (magnitude % 100) as u8;
                out.append(&[b'.', b'0' + cents / 10, b'0' + cents % 10]);
            }
            Value::Text(s) => out.append(s),
        }
    }

    /// A hash that equal values share.
    #[inline]
    pub fn hash(&self) -> u64 {
        match self {
            Value::Null => 0x9e37_79b9_7f4a_7c15,
            Value::Integer(n) => fold(*n as u64, 100),
            Value::Decimal(n) => fold(*n as u64, 1),
            Value::Text(s) => hash_bytes(s),
        }
    }
}

/// Something that bytes can be appended to.
pub trait Output {
    fn append(&mut self, bytes: &[u8]);
}

impl Output for Vec<u8> {
    #[inline]
    fn append(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

impl Output for bumpalo::collections::Vec<'_, u8> {
    #[inline]
    fn append(&mut self, bytes: &[u8]) {
        self.extend_from_slice_copy(bytes);
    }
}

pub fn print_integer(n: i64, out: &mut impl Output) {
    if n < 0 {
        out.append(b"-");
    }
    print_unsigned(n.unsigned_abs(), out);
}

fn print_unsigned(mut n: u64, out: &mut impl Output) {
    let mut digits = [0; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.append(&digits[start..]);
}

/// Hashes a number after scaling it, so that 2 and 2.00 agree. The product may
/// wrap, which keeps equal values equal.
#[inline]
fn fold(n: u64, scale: u64) -> u64 {
    let product = n.wrapping_mul(scale) as u128 * 0x9e37_79b9_7f4a_7c15;
    (product as u64) ^ (product >> 64) as u64
}

#[inline]
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash = bytes.len() as u64 ^ 0x51_7c_c1_b7_27_22_0a_95;
    let (words, tail) = bytes.as_chunks::<8>();
    for word in words {
        hash = combine(hash, u64::from_le_bytes(*word));
    }
    if !tail.is_empty() {
        let mut last = [0; 8];
        last[..tail.len()].copy_from_slice(tail);
        hash = combine(hash, u64::from_le_bytes(last));
    }
    hash
}

#[inline]
fn combine(hash: u64, word: u64) -> u64 {
    let product = (hash ^ word) as u128 * 0xa076_1d64_78bd_642f_u64 as u128;
    (product as u64) ^ (product >> 64) as u64
}

pub fn hash_row(row: &[Value]) -> u64 {
    row.iter()
        .fold(0, |hash, value| combine(hash, value.hash()))
}

#[inline]
fn integer_arithmetic<'a>(op: Arithmetic, a: i64, b: i64) -> Result<Value<'a>> {
    let result = match op {
        Arithmetic::Add => a.checked_add(b),
        Arithmetic::Subtract => a.checked_sub(b),
        Arithmetic::Multiply => a.checked_mul(b),
        Arithmetic::Divide | Arithmetic::Remainder if b == 0 => return Ok(Value::Null),
        Arithmetic::Divide => a.checked_div(b),
        Arithmetic::Remainder => Some(a.wrapping_rem(b)),
    };
    result.map(Value::Integer).ok_or(Error::Overflow)
}

#[inline]
fn decimal_arithmetic<'a>(op: Arithmetic, a: i64, b: i64) -> Result<Value<'a>> {
    let result = match op {
        Arithmetic::Add => a.checked_add(b),
        Arithmetic::Subtract => a.checked_sub(b),
        Arithmetic::Multiply => a
            .checked_mul(b)
            .map(|product| product / 100 + (product % 100 / 50)),
        Arithmetic::Divide if b == 0 => return Ok(Value::Null),
        Arithmetic::Divide => a.checked_mul(100).map(|scaled| divide_rounded(scaled, b)),
        Arithmetic::Remainder => return Err(Error::Type),
    };
    result.map(Value::Decimal).ok_or(Error::Overflow)
}

/// Division that rounds half away from zero.
pub fn divide_rounded(a: i64, b: i64) -> i64 {
    let (divisor, dividend) = (b.unsigned_abs(), a.unsigned_abs());
    let (quotient, remainder) = (dividend / divisor, dividend % divisor);
    let magnitude = quotient + (remainder >= divisor - remainder) as u64;
    if (a < 0) == (b < 0) {
        magnitude as i64
    } else {
        (magnitude as i64).wrapping_neg()
    }
}

/// Parses `-`, digits, and up to `places` digits after a point, scaled by
/// `10^places`.
fn parse_number(s: &[u8], places: usize) -> Result<i64> {
    let (negative, digits) = match s {
        [b'-', rest @ ..] => (true, rest),
        _ => (false, s),
    };
    let (whole, fraction) = match digits.iter().position(|&b| b == b'.') {
        Some(point) if (1..=places).contains(&(digits.len() - point - 1)) => {
            (&digits[..point], &digits[point + 1..])
        }
        Some(_) => return Err(Error::Type),
        None => (digits, &[][..]),
    };
    if whole.is_empty() || !whole.iter().chain(fraction).all(u8::is_ascii_digit) {
        return Err(Error::Type);
    }
    let padding = &b"00"[..places - fraction.len()];
    let mut value: i64 = 0;
    for digit in whole.iter().chain(fraction).chain(padding) {
        let digit = (digit - b'0') as i64;
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(if negative { -digit } else { digit }))
            .ok_or(Error::Overflow)?;
    }
    Ok(value)
}

/// The order of the specification: `NULL`, numbers by value, text by bytes.
impl Ord for Value<'_> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        use Value::*;
        match (self, other) {
            (Integer(a), Integer(b)) | (Decimal(a), Decimal(b)) => a.cmp(b),
            (Text(a), Text(b)) => a.cmp(b),
            (Integer(a), Decimal(b)) => (*a as i128 * 100).cmp(&(*b as i128)),
            (Decimal(a), Integer(b)) => (*a as i128).cmp(&(*b as i128 * 100)),
            (Null, Null) => Ordering::Equal,
            (Null, _) => Ordering::Less,
            (_, Null) => Ordering::Greater,
            (Text(_), _) => Ordering::Greater,
            (_, Text(_)) => Ordering::Less,
        }
    }
}

impl PartialOrd for Value<'_> {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Value<'_> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Text(a), Value::Text(b)) => a == b,
            _ => self.cmp(other) == Ordering::Equal,
        }
    }
}

impl Eq for Value<'_> {}
