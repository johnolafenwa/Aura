//! Evaluates expressions.

use std::cell::Cell;
use std::cmp::Ordering;

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;
use hashbrown::HashTable;

use crate::ast::{Boxed, Comparison, Expr, Function, Subquery, SubqueryUse};
use crate::error::{Error, Result};
use crate::exec;
use crate::pager::Pager;
use crate::plan::SubqueryResult;
use crate::value::Value;

/// What an expression can refer to.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub arena: &'a Bump,
    pub pager: &'a Pager,
    pub row: &'a [Cell<Value<'a>>],
    pub aggregates: &'a [Value<'a>],
}

impl<'a> Scope<'a> {
    pub fn new(arena: &'a Bump, pager: &'a Pager, row: &'a [Cell<Value<'a>>]) -> Self {
        Scope {
            arena,
            pager,
            row,
            aggregates: &[],
        }
    }

    #[inline]
    pub fn eval(&self, expr: &'a Expr<'a>) -> Result<Value<'a>> {
        match expr {
            Expr::Literal(value) => Ok(*value),
            Expr::Column(column) => Ok(self.row[*column as usize].get()),
            _ => self.compute(expr),
        }
    }

    fn compute(&self, expr: &'a Expr<'a>) -> Result<Value<'a>> {
        Ok(match expr {
            Expr::Literal(value) => *value,
            Expr::Column(column) => self.row[*column as usize].get(),
            Expr::Aggregate(index) => self.aggregates[*index as usize],
            Expr::Not(_)
            | Expr::And(..)
            | Expr::Or(..)
            | Expr::Compare(..)
            | Expr::IsNull(_)
            | Expr::Between(_)
            | Expr::InList(..)
            | Expr::InQuery(..)
            | Expr::Like(..) => Value::from_truth(self.truth(expr)?),
            Expr::Negate(a) => self.eval(a)?.negate()?,
            Expr::Arithmetic(op, a, b) => Value::arithmetic(*op, self.eval(a)?, self.eval(b)?)?,
            Expr::Concat(a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                if a.is_null() || b.is_null() {
                    return Ok(Value::Null);
                }
                let mut text = BumpVec::with_capacity_in(32, self.arena);
                a.print(&mut text);
                b.print(&mut text);
                Value::Text(text.into_bump_slice())
            }
            Expr::Subquery(query) => match self.subquery(query)? {
                SubqueryResult::Value(value) => *value,
                SubqueryResult::Set { .. } => unreachable!("only IN collects a set"),
            },
            Expr::Case(case) => {
                let operand = case.operand.as_ref().map(|e| self.eval(e)).transpose()?;
                for (when, then) in case.arms.iter() {
                    let chosen = match operand {
                        Some(value) => compare(Comparison::Equal, value, self.eval(when)?),
                        None => self.truth(when)?,
                    };
                    if chosen == Some(true) {
                        return self.eval(then);
                    }
                }
                match &case.otherwise {
                    Some(expr) => self.eval(expr)?,
                    None => Value::Null,
                }
            }
            Expr::Cast(a, ty) => self.eval(a)?.cast(*ty, self.arena)?,
            Expr::Call(function, arguments) => self.call(*function, arguments)?,
            Expr::UnresolvedColumn { .. }
            | Expr::UnresolvedCall { .. }
            | Expr::UnresolvedAggregate(..) => unreachable!("names are resolved before a run"),
        })
    }

    /// The truth of a condition, without making a value of it.
    #[inline]
    pub fn truth(&self, expr: &'a Expr<'a>) -> Result<Option<bool>> {
        match expr {
            Expr::Compare(op, a, b) => Ok(compare(*op, self.eval(a)?, self.eval(b)?)),
            _ => self.compute_truth(expr),
        }
    }

    fn compute_truth(&self, expr: &'a Expr<'a>) -> Result<Option<bool>> {
        Ok(match expr {
            Expr::Compare(op, a, b) => compare(*op, self.eval(a)?, self.eval(b)?),
            Expr::Not(a) => self.truth(a)?.map(|t| !t),
            Expr::And(a, b) => match self.truth(a)? {
                Some(false) => Some(false),
                left => and(left, self.truth(b)?),
            },
            Expr::Or(a, b) => match self.truth(a)? {
                Some(true) => Some(true),
                left => match self.truth(b)? {
                    Some(true) => Some(true),
                    right => left.and(right),
                },
            },
            Expr::IsNull(a) => Some(self.eval(a)?.is_null()),
            Expr::Between([value, low, high]) => {
                let value = self.eval(value)?;
                match compare(Comparison::GreaterEqual, value, self.eval(low)?) {
                    Some(false) => Some(false),
                    above => and(
                        above,
                        compare(Comparison::LessEqual, value, self.eval(high)?),
                    ),
                }
            }
            Expr::InList(a, list) => {
                let value = self.eval(a)?;
                let mut unknown = value.is_null();
                for element in list.iter() {
                    match compare(Comparison::Equal, value, self.eval(element)?) {
                        Some(true) => return Ok(Some(true)),
                        Some(false) => {}
                        None => unknown = true,
                    }
                }
                if unknown {
                    None
                } else {
                    Some(false)
                }
            }
            Expr::InQuery(a, query) => {
                let value = self.eval(a)?;
                match self.subquery(query)? {
                    SubqueryResult::Set { values, has_null } => {
                        if values.is_empty() && !has_null {
                            Some(false)
                        } else if value.is_null() {
                            None
                        } else if values.find(value.hash(), |v| *v == value).is_some() {
                            Some(true)
                        } else if *has_null {
                            None
                        } else {
                            Some(false)
                        }
                    }
                    SubqueryResult::Value(_) => unreachable!("IN collects a set"),
                }
            }
            Expr::Like(a, b) => match (self.eval(a)?, self.eval(b)?) {
                (Value::Null, _) | (_, Value::Null) => None,
                (Value::Text(text), Value::Text(pattern)) => Some(like(text, pattern)),
                _ => return Err(Error::Type),
            },
            _ => self.eval(expr)?.truth()?,
        })
    }

    /// Whether every condition is true. The first that is not ends the test.
    #[inline]
    pub fn all_true(&self, conditions: &'a [&'a Expr<'a>]) -> Result<bool> {
        for condition in conditions {
            if self.truth(condition)? != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Runs the subqueries of an expression, so that later changes to the
    /// tables don't show in them.
    pub fn run_subqueries(&self, expr: &Expr<'a>) -> Result<()> {
        let mut result = Ok(());
        expr.walk(&mut |part| {
            if let (Expr::Subquery(query) | Expr::InQuery(_, query), Ok(())) = (part, result) {
                result = self.subquery(query).map(|_| ());
            }
        });
        result
    }

    /// The result does not borrow from any page.
    fn subquery(&self, query: &Subquery<'a>) -> Result<&'a SubqueryResult<'a>> {
        if let Some(result) = query.result.get() {
            return Ok(result);
        }
        let plan = query
            .plan
            .get()
            .expect("a subquery is planned before a run");
        let rows = exec::run_query(self.arena, self.pager, plan)?;
        let result = match query.usage {
            SubqueryUse::Exists => SubqueryResult::Value(Value::Integer(!rows.is_empty() as i64)),
            SubqueryUse::Scalar => {
                let value = rows.first().map_or(Value::Null, |row| row[0]);
                SubqueryResult::Value(own(self.arena, value))
            }
            SubqueryUse::In => {
                let mut values = HashTable::with_capacity_in(rows.len().min(1 << 12), self.arena);
                let mut has_null = false;
                for row in &rows {
                    let value = row[0];
                    if value.is_null() {
                        has_null = true;
                        continue;
                    }
                    let entry = values.entry(value.hash(), |v: &Value| *v == value, |v| v.hash());
                    if let hashbrown::hash_table::Entry::Vacant(entry) = entry {
                        entry.insert(own(self.arena, value));
                    }
                }
                SubqueryResult::Set { values, has_null }
            }
        };
        let result = &*self.arena.alloc(result);
        query.result.set(Some(result));
        Ok(result)
    }

    fn call(&self, function: Function, arguments: &'a [Boxed<'a>]) -> Result<Value<'a>> {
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
                let (a, b) = (self.eval(arguments[0])?, self.eval(arguments[1])?);
                let equal = compare(Comparison::Equal, a, b) == Some(true);
                return Ok(if equal { Value::Null } else { a });
            }
            _ => {}
        }
        let mut values = [Value::Null; 3];
        for (value, argument) in values.iter_mut().zip(arguments) {
            *value = self.eval(argument)?;
        }
        if values[..arguments.len()].iter().any(Value::is_null) {
            return Ok(Value::Null);
        }
        let [first, second, third] = values;
        if function == Function::Abs {
            return first.absolute();
        }
        let Value::Text(s) = first else {
            return Err(Error::Type);
        };
        Ok(match (function, second, third) {
            (Function::Length, ..) => Value::Integer(count_characters(s) as i64),
            (Function::Lower, ..) => {
                let copy = self.arena.alloc_slice_copy(s);
                copy.make_ascii_lowercase();
                Value::Text(copy)
            }
            (Function::Upper, ..) => {
                let copy = self.arena.alloc_slice_copy(s);
                copy.make_ascii_uppercase();
                Value::Text(copy)
            }
            (Function::Trim, ..) => {
                let start = s.iter().position(|&b| b != b' ').unwrap_or(s.len());
                let end = s
                    .iter()
                    .rposition(|&b| b != b' ')
                    .map_or(start, |last| last + 1);
                Value::Text(&s[start..end])
            }
            (Function::Substr, Value::Integer(start), Value::Integer(count)) => {
                Value::Text(substring(s, start, count))
            }
            (Function::Replace, Value::Text(from), Value::Text(to)) => {
                Value::Text(self.replace(s, from, to))
            }
            (Function::Instr, Value::Text(part), _) => {
                let position = find(s, part).map_or(0, |at| count_characters(&s[..at]) + 1);
                Value::Integer(position as i64)
            }
            _ => return Err(Error::Type),
        })
    }

    fn replace(&self, s: &'a [u8], from: &[u8], to: &[u8]) -> &'a [u8] {
        if from.is_empty() {
            return s;
        }
        let mut out = BumpVec::with_capacity_in(s.len(), self.arena);
        let mut rest = s;
        while let Some(at) = find(rest, from) {
            out.extend_from_slice_copy(&rest[..at]);
            out.extend_from_slice_copy(to);
            rest = &rest[at + from.len()..];
        }
        out.extend_from_slice_copy(rest);
        out.into_bump_slice()
    }
}

/// A value whose text is in the arena.
pub fn own<'a>(arena: &'a Bump, value: Value) -> Value<'a> {
    match value {
        Value::Null => Value::Null,
        Value::Integer(n) => Value::Integer(n),
        Value::Decimal(n) => Value::Decimal(n),
        Value::Text(s) => Value::Text(arena.alloc_slice_copy(s)),
    }
}

#[inline]
fn and(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

#[inline]
fn compare(op: Comparison, left: Value, right: Value) -> Option<bool> {
    let order = match (left, right) {
        (Value::Integer(a), Value::Integer(b)) => a.cmp(&b),
        (Value::Null, _) | (_, Value::Null) => return None,
        (Value::Text(a), Value::Text(b)) if op == Comparison::Equal => return Some(a == b),
        _ => left.cmp(&right),
    };
    Some(match op {
        Comparison::Equal => order == Ordering::Equal,
        Comparison::NotEqual => order != Ordering::Equal,
        Comparison::Less => order == Ordering::Less,
        Comparison::LessEqual => order != Ordering::Greater,
        Comparison::Greater => order == Ordering::Greater,
        Comparison::GreaterEqual => order != Ordering::Less,
    })
}

fn starts_character(byte: u8) -> bool {
    byte & 0xc0 != 0x80
}

fn count_characters(s: &[u8]) -> usize {
    s.iter().filter(|&&b| starts_character(b)).count()
}

fn find(s: &[u8], part: &[u8]) -> Option<usize> {
    if part.is_empty() {
        return Some(0);
    }
    s.windows(part.len()).position(|window| window == part)
}

/// `count` characters from `start`, which counts from 1.
fn substring(s: &[u8], start: i64, count: i64) -> &[u8] {
    let end = start.saturating_add(count.max(0)).max(1);
    let start = start.max(1);
    if end <= start {
        return &[];
    }
    // The byte at which the character after `skipped` others starts.
    let byte_at = |from: usize, skipped: i64| {
        let skipped = usize::try_from(skipped).unwrap_or(usize::MAX);
        if skipped >= s.len() - from {
            return s.len();
        }
        let prefix = &s[from..from + skipped];
        if prefix.is_ascii() && s.get(from + skipped).is_none_or(|&b| starts_character(b)) {
            return from + skipped;
        }
        let mut starts = (from..s.len()).filter(|&at| starts_character(s[at]));
        starts.nth(skipped).unwrap_or(s.len())
    };
    let first = byte_at(0, start - 1);
    &s[first..byte_at(first, end - start)]
}

/// Matches `%` with any run and `_` with one character. A mismatch goes back
/// to the last `%` and lets it take one more character.
fn like(text: &[u8], pattern: &[u8]) -> bool {
    let character_end = |at: usize| {
        let mut next = at + 1;
        while next < text.len() && !starts_character(text[next]) {
            next += 1;
        }
        next
    };
    let (mut t, mut p) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    loop {
        if pattern.get(p) == Some(&b'%') {
            p += 1;
            if p == pattern.len() {
                return true;
            }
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
