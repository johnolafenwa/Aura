//! Evaluates expressions.

use std::cmp::Ordering;

use crate::ast::Comparison;
use crate::error::{Error, Result};
use crate::exec;
use crate::pager::Pager;
use crate::plan::{Expr, Function, Subquery, SubqueryResult, SubqueryUse};
use crate::value::Value;

/// What an expression can refer to.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub pager: &'a Pager,
    pub row: &'a [Value],
    pub aggregates: &'a [Value],
}

impl<'a> Scope<'a> {
    pub fn of_row(pager: &'a Pager, row: &'a [Value]) -> Self {
        Scope {
            pager,
            row,
            aggregates: &[],
        }
    }

    pub fn eval(&self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Literal(value) => value.clone(),
            Expr::Column(column) => self.row[*column].clone(),
            Expr::Aggregate(index) => self.aggregates[*index].clone(),
            Expr::Negate(a) => self.eval(a)?.negate()?,
            Expr::Not(a) => Value::from_truth(self.truth(a)?.map(|t| !t)),
            Expr::And(a, b) => Value::from_truth(match self.truth(a)? {
                Some(false) => Some(false),
                left => and(left, self.truth(b)?),
            }),
            Expr::Or(a, b) => Value::from_truth(match self.truth(a)? {
                Some(true) => Some(true),
                left => match self.truth(b)? {
                    Some(true) => Some(true),
                    right => left.and(right),
                },
            }),
            Expr::Arithmetic(op, a, b) => Value::arithmetic(*op, &self.eval(a)?, &self.eval(b)?)?,
            Expr::Concat(a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                if a.is_null() || b.is_null() {
                    Value::Null
                } else {
                    Value::Text(format!("{a}{b}").into())
                }
            }
            Expr::Compare(op, a, b) => {
                Value::from_truth(compare(*op, &self.eval(a)?, &self.eval(b)?))
            }
            Expr::IsNull(a) => Value::from_truth(Some(self.eval(a)?.is_null())),
            Expr::Between { value, low, high } => {
                let value = self.eval(value)?;
                let above = compare(Comparison::GreaterEqual, &value, &self.eval(low)?);
                Value::from_truth(if above == Some(false) {
                    above
                } else {
                    and(
                        above,
                        compare(Comparison::LessEqual, &value, &self.eval(high)?),
                    )
                })
            }
            Expr::InList(a, list) => {
                let value = self.eval(a)?;
                let mut unknown = value.is_null();
                for element in list {
                    match compare(Comparison::Equal, &value, &self.eval(element)?) {
                        Some(true) => return Ok(Value::Integer(1)),
                        Some(false) => {}
                        None => unknown = true,
                    }
                }
                Value::from_truth(if unknown { None } else { Some(false) })
            }
            Expr::InQuery(a, query) => {
                let value = self.eval(a)?;
                match self.subquery(query)? {
                    SubqueryResult::Set { values, has_null } => {
                        Value::from_truth(if values.is_empty() && !has_null {
                            Some(false)
                        } else if value.is_null() {
                            None
                        } else if values.contains(&value) {
                            Some(true)
                        } else if *has_null {
                            None
                        } else {
                            Some(false)
                        })
                    }
                    SubqueryResult::Value(_) => unreachable!("IN collects a set"),
                }
            }
            Expr::Like(a, b) => match (self.eval(a)?, self.eval(b)?) {
                (Value::Null, _) | (_, Value::Null) => Value::Null,
                (Value::Text(text), Value::Text(pattern)) => {
                    Value::from_truth(Some(like(&text, &pattern)))
                }
                _ => return Err(Error::Type),
            },
            Expr::Subquery(query) => match self.subquery(query)? {
                SubqueryResult::Value(value) => value.clone(),
                SubqueryResult::Set { .. } => unreachable!("only IN collects a set"),
            },
            Expr::Case {
                operand,
                arms,
                otherwise,
            } => {
                let operand = operand.as_ref().map(|e| self.eval(e)).transpose()?;
                for (when, then) in arms {
                    let chosen = match &operand {
                        Some(value) => compare(Comparison::Equal, value, &self.eval(when)?),
                        None => self.truth(when)?,
                    };
                    if chosen == Some(true) {
                        return self.eval(then);
                    }
                }
                match otherwise {
                    Some(expr) => self.eval(expr)?,
                    None => Value::Null,
                }
            }
            Expr::Cast(a, ty) => self.eval(a)?.cast(*ty)?,
            Expr::Call(function, arguments) => self.call(*function, arguments)?,
        })
    }

    pub fn truth(&self, expr: &Expr) -> Result<Option<bool>> {
        self.eval(expr)?.truth()
    }

    /// Whether every condition is true. The first that is not ends the test.
    pub fn all_true(&self, conditions: &[Expr]) -> Result<bool> {
        for condition in conditions {
            if self.truth(condition)? != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Runs the subqueries of an expression, so that later changes to the
    /// tables don't show in them.
    pub fn run_subqueries(&self, expr: &Expr) -> Result<()> {
        let mut result = Ok(());
        expr.walk(&mut |part| {
            if let (Expr::Subquery(query) | Expr::InQuery(_, query), Ok(())) = (part, result) {
                result = self.subquery(query).map(|_| ());
            }
        });
        result
    }

    fn subquery<'q>(&self, query: &'q Subquery) -> Result<&'q SubqueryResult> {
        if let Some(result) = query.result.get() {
            return Ok(result);
        }
        let rows = exec::run_query(self.pager, &query.plan)?;
        let first_columns = |rows: Vec<Vec<Value>>| rows.into_iter().flatten();
        let result = match query.usage {
            SubqueryUse::Exists => SubqueryResult::Value(Value::Integer(!rows.is_empty() as i64)),
            SubqueryUse::Scalar => {
                SubqueryResult::Value(first_columns(rows).next().unwrap_or(Value::Null))
            }
            SubqueryUse::In => {
                let has_null = rows.iter().any(|row| row[0].is_null());
                let values = first_columns(rows)
                    .filter(|value| !value.is_null())
                    .collect();
                SubqueryResult::Set { values, has_null }
            }
        };
        Ok(query.result.get_or_init(|| result))
    }

    fn call(&self, function: Function, arguments: &[Expr]) -> Result<Value> {
        match function {
            Function::Coalesce => {
                for argument in arguments {
                    let value = self.eval(argument)?;
                    if !value.is_null() {
                        return Ok(value);
                    }
                }
                return Ok(Value::Null);
            }
            Function::NullIf => {
                let (a, b) = (self.eval(&arguments[0])?, self.eval(&arguments[1])?);
                let equal = compare(Comparison::Equal, &a, &b) == Some(true);
                return Ok(if equal { Value::Null } else { a });
            }
            _ => {}
        }
        let mut values = [Value::Null, Value::Null, Value::Null];
        for (value, argument) in values.iter_mut().zip(arguments) {
            *value = self.eval(argument)?;
        }
        if values[..arguments.len()].iter().any(Value::is_null) {
            return Ok(Value::Null);
        }
        let [first, second, third] = &values;
        if function == Function::Abs {
            return first.absolute();
        }
        let Value::Text(s) = first else {
            return Err(Error::Type);
        };
        Ok(match (function, second, third) {
            (Function::Length, ..) => Value::Integer(s.chars().count() as i64),
            (Function::Lower, ..) => Value::Text(s.to_ascii_lowercase().into()),
            (Function::Upper, ..) => Value::Text(s.to_ascii_uppercase().into()),
            (Function::Trim, ..) => Value::text(s.trim_matches(' ')),
            (Function::Substr, Value::Integer(start), Value::Integer(count)) => {
                Value::text(substring(s, *start, *count))
            }
            (Function::Replace, Value::Text(from), Value::Text(to)) => {
                if from.is_empty() {
                    first.clone()
                } else {
                    Value::Text(s.replace(&**from, to).into())
                }
            }
            (Function::Instr, Value::Text(part), _) => {
                let position = s.find(&**part).map_or(0, |at| s[..at].chars().count() + 1);
                Value::Integer(position as i64)
            }
            _ => return Err(Error::Type),
        })
    }
}

fn and(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn compare(op: Comparison, left: &Value, right: &Value) -> Option<bool> {
    let order = left.compare(right)?;
    Some(match op {
        Comparison::Equal => order == Ordering::Equal,
        Comparison::NotEqual => order != Ordering::Equal,
        Comparison::Less => order == Ordering::Less,
        Comparison::LessEqual => order != Ordering::Greater,
        Comparison::Greater => order == Ordering::Greater,
        Comparison::GreaterEqual => order != Ordering::Less,
    })
}

/// `count` characters from `start`, which counts from 1.
fn substring(s: &str, start: i64, count: i64) -> &str {
    let end = start.saturating_add(count.max(0)).max(1);
    let start = start.max(1);
    let byte_at = |position: i64| {
        let skipped = usize::try_from(position - 1).unwrap_or(usize::MAX);
        s.char_indices().nth(skipped).map_or(s.len(), |(at, _)| at)
    };
    if end <= start {
        ""
    } else {
        &s[byte_at(start)..byte_at(end)]
    }
}

/// Matches `%` with any run and `_` with one character. A mismatch goes back
/// to the last `%` and lets it take one more character.
fn like(text: &str, pattern: &str) -> bool {
    let (text, pattern) = (text.as_bytes(), pattern.as_bytes());
    let character_end = |at: usize| {
        (at + 1..text.len())
            .find(|&next| text[next] & 0xc0 != 0x80)
            .unwrap_or(text.len())
    };
    let (mut t, mut p) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    loop {
        if pattern.get(p) == Some(&b'%') {
            p += 1;
            retry = Some((t, p));
            continue;
        }
        if t == text.len() {
            return p == pattern.len();
        }
        match pattern.get(p) {
            Some(b'_') => {
                t = character_end(t);
                p += 1;
            }
            Some(byte) if byte.eq_ignore_ascii_case(&text[t]) => {
                t += 1;
                p += 1;
            }
            _ => {
                let Some((from, after)) = retry else {
                    return false;
                };
                t = character_end(from);
                p = after;
                retry = Some((t, p));
            }
        }
    }
}
