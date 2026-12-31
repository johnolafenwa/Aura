//! Typed expressions and their evaluation, one column at a time.

use std::cmp::Ordering;
use std::collections::HashSet;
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

/// The rows of a batch that an expression is needed for.
#[derive(Clone, Copy)]
pub enum Rows<'a> {
    /// Every row of a batch of this size.
    All(usize),
    These(&'a [usize]),
}

impl Rows<'_> {
    fn count(self) -> usize {
        match self {
            Rows::All(count) => count,
            Rows::These(rows) => rows.len(),
        }
    }

    /// The rows at some places of this selection.
    fn at(self, places: &[usize]) -> Vec<usize> {
        match self {
            Rows::All(_) => places.to_vec(),
            Rows::These(rows) => places.iter().map(|&place| rows[place]).collect(),
        }
    }
}

impl Expr {
    /// One value for each of `rows`.
    pub fn eval(&self, columns: &[Rc<Column>], rows: Rows) -> Result<Rc<Column>> {
        let eval = |expr: &Expr| expr.eval(columns, rows);
        let column = match &self.kind {
            ExprKind::Constant(value) => Column::repeated(self.ty, value, rows.count()),
            ExprKind::Column(index) => match rows {
                Rows::All(_) => return Ok(columns[*index].clone()),
                Rows::These(rows) => columns[*index].take(rows),
            },
            ExprKind::Convert(inner) => convert_column(&*eval(inner)?, inner.ty, self.ty)?,
            ExprKind::Neg(inner) => match &*eval(inner)? {
                Column::Int(v) => {
                    Column::Int(try_map(v, |v| v.checked_neg().ok_or(Error::Overflow))?)
                }
                Column::Float(v) => Column::Float(map(v, |v| -v)),
                _ => unreachable!("only numbers have a sign"),
            },
            ExprKind::Not(inner) => Column::Bool(map(eval(inner)?.bools(), |v| !v)),
            ExprKind::And(left, right) => logic(left, right, false, columns, rows)?,
            ExprKind::Or(left, right) => logic(left, right, true, columns, rows)?,
            ExprKind::Arith(op, left, right) => {
                arithmetic(*op, self.ty, left.ty, &*eval(left)?, &*eval(right)?)?
            }
            ExprKind::Compare(op, left, right) => {
                let holds = match op {
                    CompareOp::Eq => Ordering::is_eq,
                    CompareOp::Ne => Ordering::is_ne,
                    CompareOp::Lt => Ordering::is_lt,
                    CompareOp::Le => Ordering::is_le,
                    CompareOp::Gt => Ordering::is_gt,
                    CompareOp::Ge => Ordering::is_ge,
                };
                Column::Bool(compare(&*eval(left)?, &*eval(right)?, holds))
            }
            ExprKind::In(inner, items) => Column::Bool(contained(&*eval(inner)?, items)),
            ExprKind::Between(inner, low, high) => {
                let (value, low, high) = (eval(inner)?, eval(low)?, eval(high)?);
                let above = compare(&value, &low, Ordering::is_ge);
                let below = compare(&value, &high, Ordering::is_le);
                Column::Bool(zip(&above, &below, |a, b| *a && *b))
            }
            ExprKind::IsNull(inner) => Column::Bool(
                eval(inner)?
                    .present()
                    .map(|present| Some(!present))
                    .collect(),
            ),
            ExprKind::Call(Function::If, arguments) => {
                let condition = eval(&arguments[0])?;
                let chosen = |value: &Option<bool>| *value == Some(true);
                let (yes, no): (Vec<usize>, Vec<usize>) =
                    (0..rows.count()).partition(|&place| chosen(&condition.bools()[place]));
                let first = arguments[1].eval(columns, Rows::These(&rows.at(&yes)))?;
                let second = arguments[2].eval(columns, Rows::These(&rows.at(&no)))?;
                // The values of the first branch, then those of the second, put
                // in order.
                let mut both = (*first).clone();
                both.extend(&second);
                let (mut next_first, mut next_second) = (0..yes.len(), yes.len()..rows.count());
                let order: Vec<usize> = condition
                    .bools()
                    .iter()
                    .filter_map(|v| {
                        if chosen(v) {
                            next_first.next()
                        } else {
                            next_second.next()
                        }
                    })
                    .collect();
                both.take(&order)
            }
            ExprKind::Call(Function::Coalesce, arguments) => {
                let mut found = (*eval(&arguments[0])?).clone();
                for argument in &arguments[1..] {
                    let open: Vec<usize> = (0..rows.count())
                        .zip(found.present())
                        .filter_map(|(place, present)| (!present).then_some(place))
                        .collect();
                    if open.is_empty() {
                        break;
                    }
                    let more = argument.eval(columns, Rows::These(&rows.at(&open)))?;
                    let mut order: Vec<usize> = (0..rows.count()).collect();
                    for (at, &place) in open.iter().enumerate() {
                        order[place] = rows.count() + at;
                    }
                    found.extend(&more);
                    found = found.take(&order);
                }
                found
            }
            ExprKind::Call(function, arguments) => {
                let values = arguments.iter().map(eval).collect::<Result<Vec<_>>>()?;
                let values: Vec<&Column> = values.iter().map(|column| &**column).collect();
                call(*function, arguments[0].ty, &values)?
            }
        };
        Ok(Rc::new(column))
    }
}

/// `f` of every value that is not null.
fn map<A, T>(values: &[Option<A>], f: impl Fn(&A) -> T) -> Vec<Option<T>> {
    values.iter().map(|value| value.as_ref().map(&f)).collect()
}

fn try_map<A, T>(values: &[Option<A>], f: impl Fn(&A) -> Result<T>) -> Result<Vec<Option<T>>> {
    values
        .iter()
        .map(|value| value.as_ref().map(&f).transpose())
        .collect()
}

/// `f` of every pair without a null.
fn zip<A, B, T>(
    left: &[Option<A>],
    right: &[Option<B>],
    f: impl Fn(&A, &B) -> T,
) -> Vec<Option<T>> {
    let pairs = left.iter().zip(right);
    pairs
        .map(|(a, b)| Some(f(a.as_ref()?, b.as_ref()?)))
        .collect()
}

fn try_zip<A, B, T>(
    left: &[Option<A>],
    right: &[Option<B>],
    f: impl Fn(&A, &B) -> Result<Option<T>>,
) -> Result<Vec<Option<T>>> {
    let pairs = left.iter().zip(right);
    pairs
        .map(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => f(a, b),
            _ => Ok(None),
        })
        .collect()
}

/// `and` and `or` in three-valued logic. `deciding` is the value of either
/// side that settles the result. The right side is evaluated only for the rows
/// that the left does not settle.
fn logic(
    left: &Expr,
    right: &Expr,
    deciding: bool,
    columns: &[Rc<Column>],
    rows: Rows,
) -> Result<Column> {
    let left = left.eval(columns, rows)?;
    let mut found = left.bools().to_vec();
    let open: Vec<usize> = (0..found.len())
        .filter(|&place| found[place] != Some(deciding))
        .collect();
    let right = right.eval(columns, Rows::These(&rows.at(&open)))?;
    for (&place, value) in open.iter().zip(right.bools()) {
        // The left side is null or the other value here.
        if found[place].is_some() || *value == Some(deciding) {
            found[place] = *value;
        }
    }
    Ok(Column::Bool(found))
}

fn compare(left: &Column, right: &Column, holds: fn(Ordering) -> bool) -> Vec<Option<bool>> {
    match (left, right) {
        (Column::Int(a), Column::Int(b)) => zip(a, b, |a, b| holds(a.cmp(b))),
        (Column::Bool(a), Column::Bool(b)) => zip(a, b, |a, b| holds(a.cmp(b))),
        (Column::Str(a), Column::Str(b)) => zip(a, b, |a, b| holds(a.cmp(b))),
        // Results are always finite, so floats have an order.
        (Column::Float(a), Column::Float(b)) => zip(a, b, |a, b| {
            holds(a.partial_cmp(b).unwrap_or(Ordering::Equal))
        }),
        _ => unreachable!("both sides have one type"),
    }
}

fn contained(column: &Column, items: &[Value]) -> Vec<Option<bool>> {
    match column {
        Column::Int(v) => {
            let known: HashSet<i64> = items
                .iter()
                .filter_map(|v| {
                    if let Value::Int(v) = v {
                        Some(*v)
                    } else {
                        None
                    }
                })
                .collect();
            map(v, |v| known.contains(v))
        }
        Column::Str(v) => {
            let known: HashSet<&str> = items
                .iter()
                .filter_map(|v| {
                    if let Value::Str(v) = v {
                        Some(&**v)
                    } else {
                        None
                    }
                })
                .collect();
            map(v, |v| known.contains(&**v))
        }
        Column::Bool(v) => map(v, |v| items.contains(&Value::Bool(*v))),
        Column::Float(v) => map(v, |v| items.contains(&Value::Float(*v))),
        Column::Unread => unreachable!("the plan reads every column that a stage uses"),
    }
}

pub fn finite(value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::Overflow)
    }
}

/// Converts a number of type `from` to the wider type `to`.
pub fn convert(value: Value, from: Type, to: Type) -> Result<Value> {
    match (value, from, to) {
        (Value::Int(v), Type::Int, Type::Dec) => {
            v.checked_mul(100).map(Value::Int).ok_or(Error::Overflow)
        }
        (Value::Int(v), Type::Int, Type::Float) => Ok(Value::Float(v as f64)),
        (Value::Int(v), Type::Dec, Type::Float) => Ok(Value::Float(v as f64 / 100.0)),
        (value, _, _) => Ok(value),
    }
}

fn convert_column(column: &Column, from: Type, to: Type) -> Result<Column> {
    Ok(match (column, from, to) {
        (Column::Int(v), Type::Int, Type::Dec) => {
            Column::Int(try_map(v, |v| v.checked_mul(100).ok_or(Error::Overflow))?)
        }
        (Column::Int(v), Type::Int, Type::Float) => Column::Float(map(v, |v| *v as f64)),
        (Column::Int(v), Type::Dec, Type::Float) => Column::Float(map(v, |v| *v as f64 / 100.0)),
        (column, _, _) => column.clone(),
    })
}

/// The product of two `dec` counts, rounded half away from zero.
fn multiply_dec(a: i64, b: i64) -> Option<i64> {
    let product = i128::from(a) * i128::from(b);
    let half = if product < 0 { -50 } else { 50 };
    i64::try_from((product + half) / 100).ok()
}

fn arithmetic(
    op: ArithOp,
    ty: Type,
    left_ty: Type,
    left: &Column,
    right: &Column,
) -> Result<Column> {
    let int = |value: Option<i64>| value.map(Some).ok_or(Error::Overflow);
    Ok(match (left, right) {
        (Column::Int(a), Column::Int(b)) => Column::Int(match op {
            ArithOp::Add if ty == Type::Date => {
                try_zip(a, b, |a, b| date::check_range(a.checked_add(*b)).map(Some))
            }
            ArithOp::Sub if ty == Type::Date => {
                try_zip(a, b, |a, b| date::check_range(a.checked_sub(*b)).map(Some))
            }
            ArithOp::Add => try_zip(a, b, |a, b| int(a.checked_add(*b))),
            ArithOp::Sub => try_zip(a, b, |a, b| int(a.checked_sub(*b))),
            ArithOp::Mul if left_ty == Type::Dec => try_zip(a, b, |a, b| int(multiply_dec(*a, *b))),
            ArithOp::Mul => try_zip(a, b, |a, b| int(a.checked_mul(*b))),
            ArithOp::Rem => try_zip(a, b, |a, b| {
                Ok(if *b == 0 {
                    None
                } else {
                    Some(a.wrapping_rem(*b))
                })
            }),
            ArithOp::Div => unreachable!("both sides of a division are converted to float"),
        }?),
        (Column::Float(a), Column::Float(b)) => Column::Float(match op {
            ArithOp::Add => try_zip(a, b, |a, b| finite(a + b).map(Some)),
            ArithOp::Sub => try_zip(a, b, |a, b| finite(a - b).map(Some)),
            ArithOp::Mul => try_zip(a, b, |a, b| finite(a * b).map(Some)),
            ArithOp::Div => try_zip(a, b, |a, b| {
                if *b == 0.0 {
                    Ok(None)
                } else {
                    finite(a / b).map(Some)
                }
            }),
            ArithOp::Rem => unreachable!("the operands of % are ints"),
        }?),
        (Column::Str(a), Column::Str(b)) => {
            Column::Str(zip(a, b, |a, b| [&**a, &**b].concat().into()))
        }
        _ => unreachable!("the types of operands are checked before any row is read"),
    })
}

/// The part of `text` from character `start`, at most `count` long.
fn substring(text: &str, start: i64, count: i64) -> &str {
    let skip = |text: &str, chars: i64| {
        let chars = usize::try_from(chars).unwrap_or(0);
        text.char_indices()
            .nth(chars)
            .map_or(text.len(), |(at, _)| at)
    };
    let rest = &text[skip(text, start)..];
    &rest[..skip(rest, count)]
}

/// The smaller or the larger of each pair, the left one when they are equal.
fn extreme(left: &Column, right: &Column, right_wins: fn(Ordering) -> bool) -> Column {
    fn pick<T: Clone>(
        left: &[Option<T>],
        right: &[Option<T>],
        takes_right: impl Fn(&T, &T) -> bool,
    ) -> Vec<Option<T>> {
        zip(left, right, |a, b| {
            if takes_right(a, b) {
                b.clone()
            } else {
                a.clone()
            }
        })
    }
    match (left, right) {
        (Column::Int(a), Column::Int(b)) => Column::Int(pick(a, b, |a, b| right_wins(b.cmp(a)))),
        (Column::Bool(a), Column::Bool(b)) => Column::Bool(pick(a, b, |a, b| right_wins(b.cmp(a)))),
        (Column::Str(a), Column::Str(b)) => Column::Str(pick(a, b, |a, b| right_wins(b.cmp(a)))),
        (Column::Float(a), Column::Float(b)) => Column::Float(pick(a, b, |a, b| {
            right_wins(b.partial_cmp(a).unwrap_or(Ordering::Equal))
        })),
        _ => unreachable!("both arguments have one type"),
    }
}

/// Calls a function that is null when any argument is. `ty` is the type of
/// the first argument.
fn call(function: Function, ty: Type, arguments: &[&Column]) -> Result<Column> {
    Ok(match (function, arguments) {
        (Function::Year, [Column::Int(d)]) => Column::Int(map(d, |d| date::to_civil(*d).0)),
        (Function::Month, [Column::Int(d)]) => Column::Int(map(d, |d| date::to_civil(*d).1)),
        (Function::Day, [Column::Int(d)]) => Column::Int(map(d, |d| date::to_civil(*d).2)),
        (Function::Weekday, [Column::Int(d)]) => Column::Int(map(d, |d| date::weekday(*d))),
        (Function::MonthStart, [Column::Int(d)]) => Column::Int(map(d, |d| date::month_start(*d))),
        (Function::Length, [Column::Str(s)]) => Column::Int(map(s, |s| s.chars().count() as i64)),
        (Function::Lower, [Column::Str(s)]) => {
            Column::Str(map(s, |s| s.to_ascii_lowercase().into()))
        }
        (Function::Upper, [Column::Str(s)]) => {
            Column::Str(map(s, |s| s.to_ascii_uppercase().into()))
        }
        (Function::Substr, [Column::Str(s), Column::Int(starts), Column::Int(counts)]) => {
            let ranges = zip(starts, counts, |start, count| (*start, *count));
            Column::Str(zip(s, &ranges, |s, (start, count)| {
                substring(s, *start, *count).into()
            }))
        }
        (Function::Contains, [Column::Str(s), Column::Str(t)]) => {
            Column::Bool(zip(s, t, |s, t| s.contains(&**t)))
        }
        (Function::StartsWith, [Column::Str(s), Column::Str(t)]) => {
            Column::Bool(zip(s, t, |s, t| s.starts_with(&**t)))
        }
        (Function::EndsWith, [Column::Str(s), Column::Str(t)]) => {
            Column::Bool(zip(s, t, |s, t| s.ends_with(&**t)))
        }
        (Function::Replace, [Column::Str(s), Column::Str(a), Column::Str(b)]) => {
            let changes = zip(a, b, |a, b| (a.clone(), b.clone()));
            Column::Str(zip(s, &changes, |s, (a, b)| {
                if a.is_empty() {
                    s.clone()
                } else {
                    s.replace(&**a, b).into()
                }
            }))
        }
        (Function::Text, [column @ Column::Str(_)]) => (*column).clone(),
        (Function::Text, [column]) => {
            let text = |row| match column.get(row) {
                Value::Null => None,
                value => Some(Text(ty, &value).to_string().into()),
            };
            Column::Str((0..column.len()).map(text).collect())
        }
        (Function::ToInt, [Column::Int(v)]) => {
            Column::Int(map(v, |v| if ty == Type::Dec { v / 100 } else { *v }))
        }
        (Function::ToInt, [Column::Float(v)]) => {
            // The bounds are exact: 2^63 is the first float that is too large.
            let limit = -(i64::MIN as f64);
            Column::Int(try_map(v, |v| {
                if (-limit..limit).contains(v) {
                    Ok(*v as i64)
                } else {
                    Err(Error::Overflow)
                }
            })?)
        }
        (Function::Abs, [Column::Int(v)]) => {
            Column::Int(try_map(v, |v| v.checked_abs().ok_or(Error::Overflow))?)
        }
        (Function::Abs, [Column::Float(v)]) => Column::Float(map(v, |v| v.abs())),
        (Function::Sqrt, [Column::Float(v)]) => Column::Float(
            v.iter()
                .map(|v| v.filter(|v| *v >= 0.0).map(f64::sqrt))
                .collect(),
        ),
        (Function::Least, [a, b]) => extreme(a, b, Ordering::is_lt),
        (Function::Greatest, [a, b]) => extreme(a, b, Ordering::is_gt),
        _ => unreachable!("the types of arguments are checked before any row is read"),
    })
}
