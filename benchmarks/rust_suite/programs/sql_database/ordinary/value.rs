//! Values, their order, and arithmetic.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Integer,
    Decimal,
    Text,
}

/// A decimal is held as a count of hundredths.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Integer(i64),
    Decimal(i64),
    Text(Rc<str>),
}

pub type Row = Vec<Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl Value {
    pub fn text(s: &str) -> Value {
        Value::Text(Rc::from(s))
    }

    pub fn from_truth(truth: Option<bool>) -> Value {
        truth.map_or(Value::Null, |t| Value::Integer(t as i64))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Three-valued truth: `None` is unknown.
    pub fn truth(&self) -> Result<Option<bool>> {
        match self {
            Value::Null => Ok(None),
            Value::Integer(n) | Value::Decimal(n) => Ok(Some(*n != 0)),
            Value::Text(_) => Err(Error::Type),
        }
    }

    /// The SQL comparison, unknown when either side is `NULL`.
    pub fn compare(&self, other: &Value) -> Option<Ordering> {
        if self.is_null() || other.is_null() {
            None
        } else {
            Some(self.cmp(other))
        }
    }

    pub fn negate(&self) -> Result<Value> {
        match self {
            Value::Null => Ok(Value::Null),
            Value::Integer(n) => n.checked_neg().map(Value::Integer).ok_or(Error::Overflow),
            Value::Decimal(n) => n.checked_neg().map(Value::Decimal).ok_or(Error::Overflow),
            Value::Text(_) => Err(Error::Type),
        }
    }

    pub fn absolute(&self) -> Result<Value> {
        match self {
            Value::Integer(n) | Value::Decimal(n) if *n < 0 => self.negate(),
            Value::Text(_) => Err(Error::Type),
            _ => Ok(self.clone()),
        }
    }

    pub fn arithmetic(op: Arithmetic, left: &Value, right: &Value) -> Result<Value> {
        match (left, right) {
            (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
            (Value::Text(_), _) | (_, Value::Text(_)) => Err(Error::Type),
            (Value::Integer(a), Value::Integer(b)) => integer_arithmetic(op, *a, *b),
            _ => decimal_arithmetic(op, left.hundredths()?, right.hundredths()?),
        }
    }

    /// The count of hundredths of a number.
    pub fn hundredths(&self) -> Result<i64> {
        match self {
            Value::Integer(n) => n.checked_mul(100).ok_or(Error::Overflow),
            Value::Decimal(n) => Ok(*n),
            _ => Err(Error::Type),
        }
    }

    /// Converts a value to a column's type for storage.
    pub fn store_as(self, ty: Type) -> Result<Value> {
        match (self, ty) {
            (Value::Null, _) => Ok(Value::Null),
            (value @ Value::Integer(_), Type::Integer)
            | (value @ Value::Decimal(_), Type::Decimal)
            | (value @ Value::Text(_), Type::Text) => Ok(value),
            (Value::Integer(n), Type::Decimal) => n
                .checked_mul(100)
                .map(Value::Decimal)
                .ok_or(Error::Overflow),
            (Value::Decimal(n), Type::Integer) if n % 100 == 0 => Ok(Value::Integer(n / 100)),
            _ => Err(Error::Type),
        }
    }

    pub fn cast(&self, ty: Type) -> Result<Value> {
        match (self, ty) {
            (Value::Null, _) => Ok(Value::Null),
            (Value::Text(_), Type::Text) => Ok(self.clone()),
            (_, Type::Text) => Ok(Value::Text(self.to_string().into())),
            (Value::Text(s), Type::Integer) => parse_number(s, 0).map(Value::Integer),
            (Value::Text(s), Type::Decimal) => parse_number(s, 2).map(Value::Decimal),
            (Value::Decimal(n), Type::Integer) => Ok(Value::Integer(n / 100)),
            (Value::Integer(_), Type::Integer) => Ok(self.clone()),
            (_, Type::Decimal) => self.hundredths().map(Value::Decimal),
        }
    }
}

fn integer_arithmetic(op: Arithmetic, a: i64, b: i64) -> Result<Value> {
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

fn decimal_arithmetic(op: Arithmetic, a: i64, b: i64) -> Result<Value> {
    let result = match op {
        Arithmetic::Add => a.checked_add(b),
        Arithmetic::Subtract => a.checked_sub(b),
        Arithmetic::Multiply => a.checked_mul(b).map(|product| divide_rounded(product, 100)),
        Arithmetic::Divide if b == 0 => return Ok(Value::Null),
        Arithmetic::Divide => a.checked_mul(100).map(|scaled| divide_rounded(scaled, b)),
        Arithmetic::Remainder => return Err(Error::Type),
    };
    result.map(Value::Decimal).ok_or(Error::Overflow)
}

/// Division that rounds half away from zero.
pub fn divide_rounded(a: i64, b: i64) -> i64 {
    let (a, b) = (a as i128, b as i128);
    let magnitude = (a.abs() + b.abs() / 2) / b.abs();
    let rounded = if (a < 0) == (b < 0) {
        magnitude
    } else {
        -magnitude
    };
    rounded as i64
}

/// Parses `-`, digits, and up to `places` digits after a point, scaled by
/// `10^places`.
fn parse_number(s: &str, places: u32) -> Result<i64> {
    let (negative, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) if (1..=places as usize).contains(&fraction.len()) => {
            (whole, fraction)
        }
        Some(_) => return Err(Error::Type),
        None => (digits, ""),
    };
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(fraction) {
        return Err(Error::Type);
    }
    let padding = "00"[..places as usize - fraction.len()].bytes();
    let mut value: i64 = 0;
    for digit in whole.bytes().chain(fraction.bytes()).chain(padding) {
        let digit = (digit - b'0') as i64;
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(if negative { -digit } else { digit }))
            .ok_or(Error::Overflow)?;
    }
    Ok(value)
}

/// The order of the specification: `NULL`, numbers by value, text by bytes.
impl Ord for Value {
    fn cmp(&self, other: &Self) -> Ordering {
        use Value::*;
        match (self, other) {
            (Null, Null) => Ordering::Equal,
            (Null, _) => Ordering::Less,
            (_, Null) => Ordering::Greater,
            (Integer(a), Integer(b)) | (Decimal(a), Decimal(b)) => a.cmp(b),
            (Integer(a), Decimal(b)) => (*a as i128 * 100).cmp(&(*b as i128)),
            (Decimal(a), Integer(b)) => (*a as i128).cmp(&(*b as i128 * 100)),
            (Text(a), Text(b)) => a.cmp(b),
            (Text(_), _) => Ordering::Greater,
            (_, Text(_)) => Ordering::Less,
        }
    }
}

impl PartialOrd for Value {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Value {}

/// Equal numbers of different types hash alike.
impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Value::Null => state.write_u8(0),
            Value::Integer(n) => state.write_i128(*n as i128 * 100),
            Value::Decimal(n) => state.write_i128(*n as i128),
            Value::Text(s) => s.hash(state),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("NULL"),
            Value::Integer(n) => write!(f, "{n}"),
            Value::Decimal(n) => {
                let sign = if *n < 0 { "-" } else { "" };
                let magnitude = n.unsigned_abs();
                write!(f, "{sign}{}.{:02}", magnitude / 100, magnitude % 100)
            }
            Value::Text(s) => f.write_str(s),
        }
    }
}
