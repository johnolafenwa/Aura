//! Typed expressions and their evaluation, one row at a time.

use std::rc::Rc;

use crate::ast::{ArithOp, CompareOp};
use crate::date;
use crate::error::{Error, Result};
use crate::value::{Column, Text, Type, Value};

#[derive(Debug, Clone)]
pub struct Expr {
    pub ty: Type,
    pub kind: ExprKind,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    /// A literal, or a null of the type.
    Constant(Value),
    Column(usize),
    /// A number converted to the type.
    Convert(Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// Both sides have the type of the result, except for dates and `%`.
    Arith(ArithOp, Box<Expr>, Box<Expr>),
    /// Both sides have one type.
    Compare(CompareOp, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Vec<Value>),
    Between(Box<Expr>, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>),
    Call(Function, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Year,
    Month,
    Day,
    Weekday,
    MonthStart,
    Length,
    Lower,
    Upper,
    Substr,
    Contains,
    StartsWith,
    EndsWith,
    Replace,
    Text,
    ToInt,
    Abs,
    Sqrt,
    Least,
    Greatest,
    Coalesce,
    If,
}

impl Expr {
    pub fn eval(&self, columns: &[Rc<Column>], row: usize) -> Result<Value> {
        let eval = |expr: &Expr| expr.eval(columns, row);
        match &self.kind {
            ExprKind::Constant(value) => Ok(value.clone()),
            ExprKind::Column(index) => Ok(columns[*index].get(row)),
            ExprKind::Convert(inner) => convert(eval(inner)?, inner.ty, self.ty),
            ExprKind::Neg(inner) => match eval(inner)? {
                Value::Int(v) => Ok(Value::Int(v.checked_neg().ok_or(Error::Overflow)?)),
                Value::Float(v) => Ok(Value::Float(-v)),
                other => Ok(other),
            },
            ExprKind::Not(inner) => match eval(inner)? {
                Value::Bool(v) => Ok(Value::Bool(!v)),
                other => Ok(other),
            },
            ExprKind::And(left, right) => logic(eval(left)?, false, || eval(right)),
            ExprKind::Or(left, right) => logic(eval(left)?, true, || eval(right)),
            ExprKind::Arith(op, left, right) => {
                arithmetic(*op, self.ty, left.ty, eval(left)?, eval(right)?)
            }
            ExprKind::Compare(op, left, right) => {
                let (left, right) = (eval(left)?, eval(right)?);
                if left.is_null() || right.is_null() {
                    return Ok(Value::Null);
                }
                Ok(Value::Bool(match op {
                    CompareOp::Eq => left == right,
                    CompareOp::Ne => left != right,
                    CompareOp::Lt => left < right,
                    CompareOp::Le => left <= right,
                    CompareOp::Gt => left > right,
                    CompareOp::Ge => left >= right,
                }))
            }
            ExprKind::In(inner, items) => {
                let value = eval(inner)?;
                Ok(if value.is_null() { value } else { Value::Bool(items.contains(&value)) })
            }
            ExprKind::Between(inner, low, high) => {
                let (value, low, high) = (eval(inner)?, eval(low)?, eval(high)?);
                if value.is_null() || low.is_null() || high.is_null() {
                    return Ok(Value::Null);
                }
                Ok(Value::Bool(low <= value && value <= high))
            }
            ExprKind::IsNull(inner) => Ok(Value::Bool(eval(inner)?.is_null())),
            ExprKind::Call(Function::If, arguments) => match eval(&arguments[0])? {
                Value::Bool(true) => eval(&arguments[1]),
                _ => eval(&arguments[2]),
            },
            ExprKind::Call(Function::Coalesce, arguments) => {
                for argument in arguments {
                    let value = eval(argument)?;
                    if !value.is_null() {
                        return Ok(value);
                    }
                }
                Ok(Value::Null)
            }
            ExprKind::Call(function, arguments) => {
                // No other function takes more than three arguments.
                let mut values = [Value::Null, Value::Null, Value::Null];
                for (value, argument) in values.iter_mut().zip(arguments) {
                    *value = eval(argument)?;
                }
                call(*function, arguments[0].ty, &values[..arguments.len()])
            }
        }
    }
}

/// `and` and `or` in three-valued logic. `deciding` is the value of either
/// side that settles the result.
fn logic(left: Value, deciding: bool, right: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let decides = |value: &Value| matches!(value, Value::Bool(v) if *v == deciding);
    if decides(&left) {
        return Ok(left);
    }
    let right = right()?;
    Ok(if left.is_null() && !decides(&right) { Value::Null } else { right })
}

pub fn finite(value: f64) -> Result<Value> {
    if value.is_finite() { Ok(Value::Float(value)) } else { Err(Error::Overflow) }
}

fn int(value: Option<i64>) -> Result<Value> {
    value.map(Value::Int).ok_or(Error::Overflow)
}

/// Converts a number of type `from` to the wider type `to`.
pub fn convert(value: Value, from: Type, to: Type) -> Result<Value> {
    match (value, from, to) {
        (Value::Int(v), Type::Int, Type::Dec) => int(v.checked_mul(100)),
        (Value::Int(v), Type::Int, Type::Float) => Ok(Value::Float(v as f64)),
        (Value::Int(v), Type::Dec, Type::Float) => Ok(Value::Float(v as f64 / 100.0)),
        (value, _, _) => Ok(value),
    }
}

/// The product of two `dec` counts, rounded half away from zero.
fn multiply_dec(a: i64, b: i64) -> Option<i64> {
    let product = i128::from(a) * i128::from(b);
    let half = if product < 0 { -50 } else { 50 };
    i64::try_from((product + half) / 100).ok()
}

pub fn arithmetic(op: ArithOp, ty: Type, left_ty: Type, left: Value, right: Value) -> Result<Value> {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => match op {
            ArithOp::Add if ty == Type::Date => date::check_range(a.checked_add(b)).map(Value::Int),
            ArithOp::Sub if ty == Type::Date => date::check_range(a.checked_sub(b)).map(Value::Int),
            ArithOp::Add => int(a.checked_add(b)),
            ArithOp::Sub => int(a.checked_sub(b)),
            ArithOp::Mul if left_ty == Type::Dec => int(multiply_dec(a, b)),
            ArithOp::Mul => int(a.checked_mul(b)),
            ArithOp::Rem if b == 0 => Ok(Value::Null),
            ArithOp::Rem => Ok(Value::Int(a.wrapping_rem(b))),
            ArithOp::Div => unreachable!("both sides of a division are converted to float"),
        },
        (Value::Float(a), Value::Float(b)) => match op {
            ArithOp::Add => finite(a + b),
            ArithOp::Sub => finite(a - b),
            ArithOp::Mul => finite(a * b),
            ArithOp::Div if b == 0.0 => Ok(Value::Null),
            ArithOp::Div => finite(a / b),
            ArithOp::Rem => unreachable!("the operands of % are ints"),
        },
        (Value::Str(a), Value::Str(b)) => Ok(Value::Str([&*a, &*b].concat().into())),
        _ => Ok(Value::Null),
    }
}

/// The part of `text` from character `start`, at most `count` long.
fn substring(text: &str, start: i64, count: i64) -> &str {
    let skip = |text: &str, chars: i64| {
        let chars = usize::try_from(chars).unwrap_or(0);
        text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at)
    };
    let rest = &text[skip(text, start)..];
    &rest[..skip(rest, count)]
}

/// Calls a function that is null when any argument is.
fn call(function: Function, ty: Type, arguments: &[Value]) -> Result<Value> {
    if arguments.iter().any(Value::is_null) {
        return Ok(Value::Null);
    }
    Ok(match (function, arguments) {
        (Function::Year, [Value::Int(d)]) => Value::Int(date::to_civil(*d).0),
        (Function::Month, [Value::Int(d)]) => Value::Int(date::to_civil(*d).1),
        (Function::Day, [Value::Int(d)]) => Value::Int(date::to_civil(*d).2),
        (Function::Weekday, [Value::Int(d)]) => Value::Int(date::weekday(*d)),
        (Function::MonthStart, [Value::Int(d)]) => Value::Int(date::month_start(*d)),
        (Function::Length, [Value::Str(s)]) => Value::Int(s.chars().count() as i64),
        (Function::Lower, [Value::Str(s)]) => Value::Str(s.to_ascii_lowercase().into()),
        (Function::Upper, [Value::Str(s)]) => Value::Str(s.to_ascii_uppercase().into()),
        (Function::Substr, [Value::Str(s), Value::Int(start), Value::Int(count)]) => {
            Value::Str(substring(s, *start, *count).into())
        }
        (Function::Contains, [Value::Str(s), Value::Str(t)]) => Value::Bool(s.contains(&**t)),
        (Function::StartsWith, [Value::Str(s), Value::Str(t)]) => Value::Bool(s.starts_with(&**t)),
        (Function::EndsWith, [Value::Str(s), Value::Str(t)]) => Value::Bool(s.ends_with(&**t)),
        (Function::Replace, [Value::Str(s), Value::Str(a), Value::Str(b)]) => {
            Value::Str(if a.is_empty() { s.clone() } else { s.replace(&**a, b).into() })
        }
        (Function::Text, [value @ Value::Str(_)]) => value.clone(),
        (Function::Text, [value]) => Value::Str(Text(ty, value).to_string().into()),
        (Function::ToInt, [Value::Int(v)]) => {
            Value::Int(if ty == Type::Dec { v / 100 } else { *v })
        }
        (Function::ToInt, [Value::Float(v)]) => {
            // The bounds are exact: 2^63 is the first float that is too large.
            let limit = -(i64::MIN as f64);
            if !(-limit..limit).contains(v) {
                return Err(Error::Overflow);
            }
            Value::Int(*v as i64)
        }
        (Function::Abs, [Value::Int(v)]) => int(v.checked_abs())?,
        (Function::Abs, [Value::Float(v)]) => Value::Float(v.abs()),
        (Function::Sqrt, [Value::Float(v)]) if *v < 0.0 => Value::Null,
        (Function::Sqrt, [Value::Float(v)]) => Value::Float(v.sqrt()),
        (Function::Least, [a, b]) => if b < a { b.clone() } else { a.clone() },
        (Function::Greatest, [a, b]) => if b > a { b.clone() } else { a.clone() },
        _ => unreachable!("the types of arguments are checked before any row is read"),
    })
}
