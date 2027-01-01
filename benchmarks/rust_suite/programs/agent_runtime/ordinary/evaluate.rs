//! Evaluates expressions.

use crate::ast::{Arithmetic, Compare, Expr};
use crate::functions::{self, Function};
use crate::value::{number, Value};
use std::borrow::Cow;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Type,
    Overflow,
    Divide,
}

impl Error {
    pub fn word(self) -> &'static str {
        match self {
            Error::Type => "type",
            Error::Overflow => "overflow",
            Error::Divide => "divide",
        }
    }
}

/// Where the values of names are. The binder has given each name its place.
pub trait Scope {
    fn value(&self, place: usize) -> &Value;
}

/// A scope whose names are in one row.
impl Scope for [Value] {
    fn value(&self, place: usize) -> &Value {
        &self[place]
    }
}

pub fn evaluate<S: Scope + ?Sized>(expr: &Expr, scope: &S) -> Result<Value, Error> {
    Ok(match expr {
        Expr::Literal(value) => value.clone(),
        Expr::Template(parts) => {
            let mut text = String::new();
            for part in parts {
                text.push_str(&evaluate(part, scope)?.display());
            }
            Value::Text(text)
        }
        Expr::Name(_, place) => scope.value(*place).clone(),
        Expr::Call(_, Some(Function::If), args) => {
            let chosen = if evaluate_bool(&args[0], scope)? {
                1
            } else {
                2
            };
            evaluate(&args[chosen], scope)?
        }
        Expr::Call(name, function, args) => {
            let args = evaluate_all(args, scope)?;
            let Some(function) = function else {
                unreachable!("{name} was bound");
            };
            functions::call(*function, &args)?
        }
        Expr::Not(inner) => Value::Bool(!evaluate_bool(inner, scope)?),
        Expr::Negate(inner) => match evaluate(inner, scope)? {
            Value::Int(int) => int.checked_neg().map(Value::Int).ok_or(Error::Overflow)?,
            Value::Float(float) => float_value(-float)?,
            _ => return Err(Error::Type),
        },
        Expr::And(left, right) => {
            Value::Bool(evaluate_bool(left, scope)? && evaluate_bool(right, scope)?)
        }
        Expr::Or(left, right) => {
            Value::Bool(evaluate_bool(left, scope)? || evaluate_bool(right, scope)?)
        }
        Expr::Compare(operator, left, right) => {
            let (left, right) = (evaluate(left, scope)?, evaluate(right, scope)?);
            Value::Bool(compare(*operator, &left, &right)?)
        }
        Expr::Arithmetic(operator, left, right) => {
            let (left, right) = (evaluate(left, scope)?, evaluate(right, scope)?);
            match operator {
                Arithmetic::Add => add(&left, &right)?,
                Arithmetic::Subtract => calculate(&left, &right, i64::checked_sub, |a, b| a - b)?,
                Arithmetic::Multiply => calculate(&left, &right, i64::checked_mul, |a, b| a * b)?,
                Arithmetic::Divide => divide(&left, &right)?,
                Arithmetic::Modulo => match (left, right) {
                    (Value::Int(_), Value::Int(0)) => return Err(Error::Divide),
                    (Value::Int(a), Value::Int(b)) => Value::Int(floor_modulo(a, b)),
                    _ => return Err(Error::Type),
                },
            }
        }
        Expr::Field(base, key) => match &*evaluate_base(base, scope)? {
            Value::Object(entries) => entries.get(key).cloned().unwrap_or(Value::Null),
            Value::Null => Value::Null,
            _ => return Err(Error::Type),
        },
        Expr::Index(base, index) => {
            let base = evaluate_base(base, scope)?;
            let index = evaluate(index, scope)?;
            let found = match (&*base, &index) {
                (Value::Null, _) => None,
                (Value::Object(entries), Value::Text(key)) => entries.get(key),
                (Value::List(items), Value::Int(at)) => {
                    usize::try_from(*at).ok().and_then(|at| items.get(at))
                }
                _ => return Err(Error::Type),
            };
            found.cloned().unwrap_or(Value::Null)
        }
        Expr::List(items) => Value::List(evaluate_all(items, scope)?),
        Expr::Object(entries) => {
            let entries: Result<_, Error> = entries
                .iter()
                .map(|(key, value)| Ok((key.clone(), evaluate(value, scope)?)))
                .collect();
            Value::Object(entries?)
        }
    })
}

/// The value that an entry or item is taken from. That of a name is not copied: it can be long.
fn evaluate_base<'a, S: Scope + ?Sized>(
    base: &Expr,
    scope: &'a S,
) -> Result<Cow<'a, Value>, Error> {
    match base {
        Expr::Name(_, place) => Ok(Cow::Borrowed(scope.value(*place))),
        _ => evaluate(base, scope).map(Cow::Owned),
    }
}

fn evaluate_all<S: Scope + ?Sized>(exprs: &[Expr], scope: &S) -> Result<Vec<Value>, Error> {
    exprs.iter().map(|expr| evaluate(expr, scope)).collect()
}

/// Evaluates what has to be a bool.
pub fn evaluate_bool<S: Scope + ?Sized>(expr: &Expr, scope: &S) -> Result<bool, Error> {
    evaluate(expr, scope)?.as_bool().ok_or(Error::Type)
}

fn float_value(x: f64) -> Result<Value, Error> {
    number(x).map(Value::Float).ok_or(Error::Overflow)
}

fn as_float(value: &Value) -> Result<f64, Error> {
    match value {
        Value::Int(int) => Ok(*int as f64),
        Value::Float(float) => Ok(*float),
        _ => Err(Error::Type),
    }
}

/// Two ints by the one way and other numbers as floats by the other.
fn calculate(
    left: &Value,
    right: &Value,
    ints: fn(i64, i64) -> Option<i64>,
    floats: fn(f64, f64) -> f64,
) -> Result<Value, Error> {
    if let (Value::Int(a), Value::Int(b)) = (left, right) {
        return ints(*a, *b).map(Value::Int).ok_or(Error::Overflow);
    }
    float_value(floats(as_float(left)?, as_float(right)?))
}

pub fn add(left: &Value, right: &Value) -> Result<Value, Error> {
    match (left, right) {
        (Value::Text(a), Value::Text(b)) => Ok(Value::Text(format!("{a}{b}"))),
        (Value::List(a), Value::List(b)) => Ok(Value::List([a.as_slice(), b].concat())),
        _ => calculate(left, right, i64::checked_add, |a, b| a + b),
    }
}

fn divide(left: &Value, right: &Value) -> Result<Value, Error> {
    if as_float(right)? == 0.0 && as_float(left).is_ok() {
        return Err(Error::Divide);
    }
    calculate(left, right, floor_divide, |a, b| a / b)
}

/// The floor of the quotient. The divisor is not zero.
fn floor_divide(a: i64, b: i64) -> Option<i64> {
    let quotient = a.checked_div(b)?;
    let rounded_up = a % b != 0 && (a < 0) != (b < 0);
    Some(quotient - i64::from(rounded_up))
}

/// The remainder with the sign of the divisor, which is not zero.
fn floor_modulo(a: i64, b: i64) -> i64 {
    let rest = a.wrapping_rem(b);
    if rest != 0 && (rest < 0) != (b < 0) {
        rest + b
    } else {
        rest
    }
}

fn compare(operator: Compare, left: &Value, right: &Value) -> Result<bool, Error> {
    match operator {
        Compare::Equal => return Ok(left == right),
        Compare::NotEqual => return Ok(left != right),
        _ => {}
    }
    let order = left.compare(right).ok_or(Error::Type)?;
    Ok(match operator {
        Compare::Less => order == Ordering::Less,
        Compare::LessEqual => order != Ordering::Greater,
        Compare::Greater => order == Ordering::Greater,
        _ => order != Ordering::Less,
    })
}
