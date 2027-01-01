//! Evaluates expressions over blocks of rows. Each step handles a whole block
//! in one tight loop.
//!
//! Overflow is found with one flag for a block. Only a block with the flag is
//! looked at row by row, because a null row may have set it.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::ast::{ArithOp, CompareOp};
use crate::date;
use crate::error::{Error, Result};
use crate::expr::{Expr, ExprKind, Function, Items, Value};
use crate::format;
use crate::simd::simd_fn;
use crate::value::{Arena, Column, ColumnBuilder, Data, Rows, Slice, Type, Values, Vector};

/// Small enough for the values of a few columns to stay in the first cache.
pub const BLOCK_ROWS: usize = 2_048;

/// The column of an expression's values.
pub fn evaluate(expr: &Expr, columns: &[Column], rows: usize) -> Result<Column> {
    if let ExprKind::Column(index) = expr.kind {
        return Ok(columns[index].clone());
    }
    if let Some(column) = evaluate_entries(expr, columns, rows) {
        return Ok(column);
    }
    let arena = Rc::new(Arena::default());
    let mut builder = None;
    for_each_block(expr, columns, rows, &arena, |_, count, vector| {
        let builder = builder.get_or_insert_with(|| ColumnBuilder::new(&vector.values, rows));
        builder.push(vector, count);
    })?;
    let Some(builder) = builder else {
        return Ok(empty_column(expr.ty));
    };

    let mut owners = Vec::new();
    if expr.ty == Type::Str {
        let mut used = Vec::new();
        expr.columns(&mut used);
        owners = used
            .iter()
            .flat_map(|&index| columns[index].owners().iter().cloned())
            .collect();
        owners.push(arena.clone());
    }
    // SAFETY: `eval` makes texts in the arena or takes them from the columns
    // that the expression reads.
    Ok(unsafe { builder.finish(owners) })
}

pub fn empty_column(ty: Type) -> Column {
    let data = match ty {
        Type::Int | Type::Dec | Type::Date => Data::Int(Vec::new()),
        Type::Bool => Data::Bool(Vec::new()),
        Type::Float => Data::Float(Vec::new()),
        // SAFETY: there are no spans.
        Type::Str => Data::Str(unsafe { crate::value::Texts::new(Vec::new(), Vec::new()) }),
    };
    Column::new(data, None)
}

/// Runs an expression that reads only one column with a dictionary, once for
/// each entry. Gives `None` when that does not apply.
fn evaluate_entries(expr: &Expr, columns: &[Column], rows: usize) -> Option<Column> {
    let mut used = Vec::new();
    expr.columns(&mut used);
    let [index] = used[..] else { return None };
    let picked = columns[index].picked.as_ref()?;
    let block = &columns[index].block;
    if picked.has_missing || block.len() >= rows {
        return None;
    }
    let entries = Column {
        block: block.clone(),
        picked: None,
    };
    // An entry that no row uses may fail. Then the rows decide.
    let result = evaluate(&expr.with_only_column(), &[entries], block.len()).ok()?;
    Some(Column {
        block: result.block,
        picked: Some(picked.clone()),
    })
}

/// Whether an expression reads one column that has far fewer entries than rows.
fn few_entries(expr: &Expr, columns: &[Column], rows: usize) -> bool {
    let mut used = Vec::new();
    expr.columns(&mut used);
    used.iter()
        .all(|&index| columns[index].block.len() < rows / 16)
}

/// Calls `each` with the values of each block of rows and its first row.
pub fn for_each_block<'a>(
    expr: &Expr,
    columns: &'a [Column],
    rows: usize,
    arena: &'a Arena,
    mut each: impl FnMut(usize, usize, &Vector<'a>),
) -> Result<()> {
    for start in (0..rows).step_by(BLOCK_ROWS) {
        let count = BLOCK_ROWS.min(rows - start);
        let context = Context {
            columns,
            rows: Rows::Range { start, count },
            arena,
        };
        each(start, count, &context.eval(expr)?);
    }
    Ok(())
}

/// The rows for which a condition is true.
pub fn filter(condition: &Expr, columns: &[Column], rows: usize) -> Result<Vec<u32>> {
    let mut parts = Vec::new();
    split_and(condition, &mut parts);
    // A part that can fail must run on all rows that the parts before it do
    // not settle, so it keeps its place. Others may go in any order, and they
    // only need the rows that are left: numbers first, for all rows of a
    // block, and texts for those that remain.
    let keeps_place =
        |(index, part): (usize, &&Expr)| part.can_fail() && (index > 0 || part.uses_text());
    if parts.iter().enumerate().any(keeps_place) {
        parts = vec![condition];
    }
    let mut all_columns = columns.to_vec();
    let mut cheap = Vec::new();
    let mut costly = Vec::new();
    for part in parts {
        if part.uses_text() {
            // Few of the rows may be left when this part runs.
            let entries =
                few_entries(part, columns, rows).then(|| evaluate_entries(part, columns, rows));
            match entries.flatten() {
                Some(column) => {
                    let kind = ExprKind::Column(all_columns.len());
                    all_columns.push(column);
                    costly.insert(
                        0,
                        Expr {
                            ty: Type::Bool,
                            kind,
                        },
                    );
                }
                None => costly.push(part.clone()),
            }
        } else {
            cheap.push(part.clone());
        }
    }

    let mut kept = Vec::new();
    let arena = Arena::default();
    for start in (0..rows).step_by(BLOCK_ROWS) {
        let count = BLOCK_ROWS.min(rows - start);
        let block = Rows::Range { start, count };
        let mut mask: Option<Vec<u8>> = None;
        for part in &cheap {
            let vector = Context {
                columns: &all_columns,
                rows: block,
                arena: &arena,
            }
            .eval(part)?;
            let truth = truth(&vector, count);
            mask = Some(match mask {
                None => truth.into_vec(count),
                Some(mask) => zip(&Slice::Owned(mask), &truth, |a, b| a & b).into_vec(count),
            });
        }
        let from = kept.len();
        match mask {
            Some(mask) => push_set(&mask, start as u32, &mut kept),
            None => kept.extend(start as u32..(start + count) as u32),
        }
        for part in &costly {
            let left = Context {
                columns: &all_columns,
                rows: Rows::These(&kept[from..]),
                arena: &arena,
            };
            let truth = truth(&left.eval(part)?, kept.len() - from);
            let mut to = from;
            for index in from..kept.len() {
                kept[to] = kept[index];
                to += usize::from(truth.get(index - from));
            }
            kept.truncate(to);
        }
    }
    Ok(kept)
}

fn split_and<'e>(expr: &'e Expr, parts: &mut Vec<&'e Expr>) {
    if let ExprKind::And(left, right) = &expr.kind {
        split_and(left, parts);
        split_and(right, parts);
    } else {
        parts.push(expr);
    }
}

simd_fn! {
    /// Adds `first` plus the position of every 1.
    fn push_set(mask: &[u8], first: u32, out: &mut Vec<u32>) {
        out.reserve(mask.len() + 8);
        let mut length = out.len();
        let spare = out.as_mut_ptr();
        for (group, bytes) in mask.chunks(8).enumerate() {
            let mut word = [0; 8];
            word[..bytes.len()].copy_from_slice(bytes);
            let mut bits = u64::from_le_bytes(word);
            let base = first + 8 * group as u32;
            while bits != 0 {
                // SAFETY: there is room for one number for each byte.
                unsafe { *spare.add(length) = base + bits.trailing_zeros() / 8 };
                length += 1;
                bits &= bits - 1;
            }
        }
        // SAFETY: the numbers before `length` are written.
        unsafe { out.set_len(length) };
    }
}

/// 1 where a condition is true, 0 where it is false or null.
fn truth(vector: &Vector, count: usize) -> Slice<'static, u8> {
    match &vector.valid {
        Some(valid) => zip(vector.bools(), valid, |value, valid| value & valid),
        None => match vector.bools() {
            Slice::Same(value) => Slice::Same(*value),
            values => Slice::Owned(values.to_slice(count).into_owned()),
        },
    }
}

impl<T: Copy> Slice<'_, T> {
    fn into_vec(self, count: usize) -> Vec<T> {
        match self {
            Slice::Same(value) => vec![value; count],
            Slice::Borrowed(values) => values.to_vec(),
            Slice::Owned(values) => values,
        }
    }
}

simd_fn! {
    fn map['o, A: Copy, R](a: &Slice<A>, f: impl Fn(A) -> R) -> Slice<'o, R> {
        match a.as_slice() {
            Some(a) => Slice::Owned(a.iter().map(|a| f(*a)).collect()),
            None => Slice::Same(f(a.get(0))),
        }
    }
}

simd_fn! {
    fn zip['o, A: Copy, B: Copy, R](
        a: &Slice<A>,
        b: &Slice<B>,
        f: impl Fn(A, B) -> R,
    ) -> Slice<'o, R> {
        match (a.as_slice(), b.as_slice()) {
            (Some(a), Some(b)) => Slice::Owned(a.iter().zip(b).map(|(a, b)| f(*a, *b)).collect()),
            (Some(a), None) => {
                let b = b.get(0);
                Slice::Owned(a.iter().map(|a| f(*a, b)).collect())
            }
            (None, Some(b)) => {
                let a = a.get(0);
                Slice::Owned(b.iter().map(|b| f(a, *b)).collect())
            }
            (None, None) => Slice::Same(f(a.get(0), b.get(0))),
        }
    }
}

/// The rows where both have a value.
fn both<'a>(a: Option<Slice<'a, u8>>, b: Option<Slice<'a, u8>>) -> Option<Slice<'a, u8>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(zip(&a, &b, |a, b| a & b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Runs `f`, which also tells whether it overflowed, on two operands.
fn checked<A: Copy, B: Copy, R>(
    a: &Slice<A>,
    b: &Slice<B>,
    valid: &Option<Slice<u8>>,
    count: usize,
    f: impl Fn(A, B) -> (R, bool) + Copy,
) -> Result<Slice<'static, R>> {
    let failed = std::cell::Cell::new(false);
    let result = zip(a, b, |a, b| {
        let (value, overflow) = f(a, b);
        failed.set(failed.get() | overflow);
        value
    });
    let is_real = |row: usize| {
        valid.as_ref().is_none_or(|valid| valid.get(row) != 0) && f(a.get(row), b.get(row)).1
    };
    if failed.get() && (0..count).any(is_real) {
        return Err(Error::Overflow);
    }
    Ok(result)
}

fn date_or_overflow((days, overflow): (i64, bool)) -> (i64, bool) {
    (
        days,
        overflow | !(date::FIRST_DAY..=date::LAST_DAY).contains(&days),
    )
}

/// The product of two `dec` counts, rounded half away from zero.
#[inline(always)]
fn multiply_dec(a: i64, b: i64) -> (i64, bool) {
    let (product, overflow) = a.overflowing_mul(b);
    let near_end = product.unsigned_abs() > i64::MAX as u64 - 50;
    if overflow | near_end {
        return multiply_dec_wide(a, b);
    }
    (
        (product + (50 | product >> 63) - (product >> 63 & 49)) / 100,
        false,
    )
}

#[cold]
fn multiply_dec_wide(a: i64, b: i64) -> (i64, bool) {
    let product = i128::from(a) * i128::from(b);
    let half = if product < 0 { -50 } else { 50 };
    let rounded = (product + half) / 100;
    (rounded as i64, i64::try_from(rounded).is_err())
}

/// An `int` times a `dec`. The rule multiplies the `int` by 100 first, so that
/// must fit too, but it changes nothing else.
#[inline(always)]
fn multiply_int_dec(int: i64, dec: i64) -> (i64, bool) {
    let (product, overflow) = int.overflowing_mul(dec);
    let too_large = int.wrapping_add(i64::MAX / 100) as u64 > 2 * (i64::MAX / 100) as u64;
    (product, overflow | too_large)
}

fn finite_or_overflow(value: f64) -> (f64, bool) {
    (value, !value.is_finite())
}

fn constant<'a>(value: &Value, ty: Type, arena: &'a Arena) -> Vector<'a> {
    let null = matches!(value, Value::Null);
    let values = match (value, ty) {
        (Value::Int(v), _) => Values::Int(Slice::Same(*v)),
        (Value::Bool(v), _) => Values::Bool(Slice::Same(u8::from(*v))),
        (Value::Float(v), _) => Values::Float(Slice::Same(*v)),
        (Value::Str(v), _) => Values::Str(Slice::Same(arena.concat(&[v]))),
        (Value::Null, Type::Int | Type::Dec | Type::Date) => Values::Int(Slice::Same(0)),
        (Value::Null, Type::Bool) => Values::Bool(Slice::Same(0)),
        (Value::Null, Type::Float) => Values::Float(Slice::Same(0.0)),
        (Value::Null, Type::Str) => Values::Str(Slice::Same("")),
    };
    Vector {
        values,
        valid: null.then_some(Slice::Same(0)),
    }
}

#[inline(always)]
fn compare<T: Copy>(
    op: CompareOp,
    a: &Slice<T>,
    b: &Slice<T>,
    order: impl Fn(T, T) -> Ordering,
    equal: impl Fn(T, T) -> bool,
) -> Slice<'static, u8> {
    match op {
        CompareOp::Eq => zip(a, b, |a, b| u8::from(equal(a, b))),
        CompareOp::Ne => zip(a, b, |a, b| u8::from(!equal(a, b))),
        CompareOp::Lt => zip(a, b, |a, b| u8::from(order(a, b).is_lt())),
        CompareOp::Le => zip(a, b, |a, b| u8::from(order(a, b).is_le())),
        CompareOp::Gt => zip(a, b, |a, b| u8::from(order(a, b).is_gt())),
        CompareOp::Ge => zip(a, b, |a, b| u8::from(order(a, b).is_ge())),
    }
}

#[inline(always)]
fn compare_numbers<T: Copy + PartialOrd>(
    op: CompareOp,
    a: &Slice<T>,
    b: &Slice<T>,
) -> Slice<'static, u8> {
    match op {
        CompareOp::Eq => zip(a, b, |a, b| u8::from(a == b)),
        CompareOp::Ne => zip(a, b, |a, b| u8::from(a != b)),
        CompareOp::Lt => zip(a, b, |a, b| u8::from(a < b)),
        CompareOp::Le => zip(a, b, |a, b| u8::from(a <= b)),
        CompareOp::Gt => zip(a, b, |a, b| u8::from(a > b)),
        CompareOp::Ge => zip(a, b, |a, b| u8::from(a >= b)),
    }
}

fn compare_values(op: CompareOp, a: &Values, b: &Values) -> Slice<'static, u8> {
    match (a, b) {
        (Values::Int(a), Values::Int(b)) => compare_numbers(op, a, b),
        (Values::Float(a), Values::Float(b)) => compare_numbers(op, a, b),
        (Values::Bool(a), Values::Bool(b)) => compare_numbers(op, a, b),
        (Values::Str(a), Values::Str(b)) => compare(op, a, b, |a, b| a.cmp(b), |a, b| a == b),
        _ => unreachable!("the types are checked before any row is read"),
    }
}

/// Takes `a` where the mask is 1 and `b` elsewhere.
fn choose_slice<'a, T: Copy>(mask: &[u8], a: &Slice<'a, T>, b: &Slice<'a, T>) -> Slice<'a, T> {
    Slice::Owned(match (a.as_slice(), b.as_slice()) {
        (Some(a), Some(b)) => {
            let sides = a.iter().zip(b);
            mask.iter()
                .zip(sides)
                .map(|(m, (a, b))| if *m != 0 { *a } else { *b })
                .collect()
        }
        _ => (0..mask.len())
            .map(|i| if mask[i] != 0 { a.get(i) } else { b.get(i) })
            .collect(),
    })
}

fn choose<'a>(mask: &[u8], a: &Vector<'a>, b: &Vector<'a>) -> Vector<'a> {
    let values = match (&a.values, &b.values) {
        (Values::Int(a), Values::Int(b)) => Values::Int(choose_slice(mask, a, b)),
        (Values::Bool(a), Values::Bool(b)) => Values::Bool(choose_slice(mask, a, b)),
        (Values::Float(a), Values::Float(b)) => Values::Float(choose_slice(mask, a, b)),
        (Values::Str(a), Values::Str(b)) => Values::Str(choose_slice(mask, a, b)),
        _ => unreachable!("the types are checked before any row is read"),
    };
    let all = Slice::Same(1);
    let valid = (a.valid.is_some() || b.valid.is_some()).then(|| {
        choose_slice(
            mask,
            a.valid.as_ref().unwrap_or(&all),
            b.valid.as_ref().unwrap_or(&all),
        )
    });
    Vector { values, valid }
}

/// Spreads values made for some positions over `count` rows.
fn spread<'a>(vector: &Vector<'a>, positions: &[u32], count: usize) -> Vector<'a> {
    fn spread_slice<'a, T: Copy>(
        values: &Slice<'a, T>,
        positions: &[u32],
        count: usize,
        other: T,
    ) -> Slice<'a, T> {
        let mut all = vec![other; count];
        for (index, &position) in positions.iter().enumerate() {
            all[position as usize] = values.get(index);
        }
        Slice::Owned(all)
    }
    let values = match &vector.values {
        Values::Int(v) => Values::Int(spread_slice(v, positions, count, 0)),
        Values::Bool(v) => Values::Bool(spread_slice(v, positions, count, 0)),
        Values::Float(v) => Values::Float(spread_slice(v, positions, count, 0.0)),
        Values::Str(v) => Values::Str(spread_slice(v, positions, count, "")),
    };
    let valid = vector
        .valid
        .as_ref()
        .map(|valid| spread_slice(valid, positions, count, 0));
    Vector { values, valid }
}

/// The part of `text` from character `start`, at most `count` long.
fn substring(text: &str, start: i64, count: i64) -> &str {
    let (start, count) = (start.max(0) as u64, count.max(0) as u64);
    // Only the part up to the end of the result has to be ASCII.
    let end = start.saturating_add(count).min(text.len() as u64) as usize;
    if let Some(part) = text.get(..end).filter(|part| part.is_ascii()) {
        return &part[(start as usize).min(end)..];
    }
    let skip = |text: &str, chars: u64| {
        let nth = usize::try_from(chars).unwrap_or(usize::MAX);
        text.char_indices()
            .nth(nth)
            .map_or(text.len(), |(at, _)| at)
    };
    let rest = &text[skip(text, start)..];
    &rest[..skip(rest, count)]
}

fn replace<'a>(text: &'a str, from: &str, to: &str, arena: &'a Arena) -> &'a str {
    if from.is_empty() || !text.contains(from) {
        return text;
    }
    let mut parts = Vec::new();
    for (index, part) in text.split(from).enumerate() {
        if index > 0 {
            parts.push(to);
        }
        parts.push(part);
    }
    arena.concat(&parts)
}

/// What an evaluation reads and where it puts new texts.
struct Context<'a, 'r> {
    columns: &'a [Column],
    rows: Rows<'r>,
    arena: &'a Arena,
}

impl<'a> Context<'a, '_> {
    /// Evaluates for some positions of these rows only.
    fn eval_at(&self, expr: &Expr, positions: &[u32]) -> Result<Vector<'a>> {
        let rows = self.rows.at(positions);
        let part = Context {
            columns: self.columns,
            rows: Rows::These(&rows),
            arena: self.arena,
        };
        Ok(spread(&part.eval(expr)?, positions, self.rows.count()))
    }

    /// Evaluates where the mask is 1. Other rows may hold anything.
    fn eval_where(&self, expr: &Expr, mask: &[u8]) -> Result<Vector<'a>> {
        if !expr.can_fail() || !mask.contains(&0) {
            return self.eval(expr);
        }
        let mut positions = Vec::new();
        push_set(mask, 0, &mut positions);
        self.eval_at(expr, &positions)
    }

    fn eval(&self, expr: &Expr) -> Result<Vector<'a>> {
        let count = self.rows.count();
        match &expr.kind {
            ExprKind::Constant(value) => Ok(constant(value, expr.ty, self.arena)),
            ExprKind::Column(index) => Ok(self.columns[*index].read(self.rows)),
            ExprKind::Convert(inner) => self.convert(expr.ty, inner),
            ExprKind::Neg(inner) => {
                let inner = self.eval(inner)?;
                let values = match &inner.values {
                    Values::Int(v) => Values::Int(checked(
                        v,
                        &Slice::Same(()),
                        &inner.valid,
                        count,
                        |v, ()| v.overflowing_neg(),
                    )?),
                    _ => Values::Float(map(inner.floats(), |v| -v)),
                };
                Ok(Vector {
                    values,
                    valid: inner.valid,
                })
            }
            ExprKind::Not(inner) => {
                let inner = self.eval(inner)?;
                let values = Values::Bool(map(inner.bools(), |v| v ^ 1));
                Ok(Vector {
                    values,
                    valid: inner.valid,
                })
            }
            ExprKind::And(left, right) => self.logic(left, right, 0),
            ExprKind::Or(left, right) => self.logic(left, right, 1),
            ExprKind::Arith(op, left, right) => self.arithmetic(*op, expr.ty, left, right),
            ExprKind::Compare(op, left, right) => {
                let (left, right) = (self.eval(left)?, self.eval(right)?);
                let values = compare_values(*op, &left.values, &right.values);
                Ok(Vector {
                    values: Values::Bool(values),
                    valid: both(left.valid, right.valid),
                })
            }
            ExprKind::In(inner, items) => {
                let inner = self.eval(inner)?;
                let values = match items {
                    // A few comparisons without branches beat a search.
                    Items::Int(items) if items.len() <= 8 => map(inner.ints(), |v| {
                        items
                            .iter()
                            .fold(0, |found, item| found | u8::from(*item == v))
                    }),
                    Items::Int(items) => {
                        map(inner.ints(), |v| u8::from(items.binary_search(&v).is_ok()))
                    }
                    Items::Float(items) => map(inner.floats(), |v| u8::from(items.contains(&v))),
                    Items::Bool {
                        with_false,
                        with_true,
                    } => map(inner.bools(), |v| {
                        u8::from(if v != 0 { *with_true } else { *with_false })
                    }),
                    Items::Str(items) => map(inner.texts(), |v| {
                        u8::from(items.binary_search_by(|item| (**item).cmp(v)).is_ok())
                    }),
                };
                Ok(Vector {
                    values: Values::Bool(values),
                    valid: inner.valid,
                })
            }
            ExprKind::Between(inner, low, high) => {
                let (inner, low, high) = (self.eval(inner)?, self.eval(low)?, self.eval(high)?);
                let above = compare_values(CompareOp::Ge, &inner.values, &low.values);
                let below = compare_values(CompareOp::Le, &inner.values, &high.values);
                let values = Values::Bool(zip(&above, &below, |a, b| a & b));
                Ok(Vector {
                    values,
                    valid: both(both(inner.valid, low.valid), high.valid),
                })
            }
            ExprKind::IsNull(inner) => {
                let values = match self.eval(inner)?.valid {
                    Some(valid) => map(&valid, |valid| valid ^ 1),
                    None => Slice::Same(0),
                };
                Ok(Vector::new(Values::Bool(values)))
            }
            ExprKind::Call(Function::If, arguments) => {
                let condition = truth(&self.eval(&arguments[0])?, count).into_vec(count);
                let negated: Vec<u8> = condition.iter().map(|v| v ^ 1).collect();
                let a = self.eval_where(&arguments[1], &condition)?;
                let b = self.eval_where(&arguments[2], &negated)?;
                Ok(choose(&condition, &a, &b))
            }
            ExprKind::Call(Function::Coalesce, arguments) => {
                let mut result = self.eval(&arguments[0])?;
                for argument in &arguments[1..] {
                    let Some(valid) = &result.valid else { break };
                    let found = valid.to_slice(count).into_owned();
                    let missing: Vec<u8> = found.iter().map(|v| v ^ 1).collect();
                    let other = self.eval_where(argument, &missing)?;
                    result = choose(&found, &result, &other);
                }
                Ok(result)
            }
            ExprKind::Call(function, arguments) => self.call(*function, arguments),
        }
    }

    fn convert(&self, ty: Type, inner: &Expr) -> Result<Vector<'a>> {
        let vector = self.eval(inner)?;
        let ints = vector.ints();
        let values = match (inner.ty, ty) {
            (Type::Int, Type::Dec) => Values::Int(checked(
                ints,
                &Slice::Same(100i64),
                &vector.valid,
                self.rows.count(),
                i64::overflowing_mul,
            )?),
            (Type::Int, _) => Values::Float(map(ints, |v| v as f64)),
            _ => Values::Float(map(ints, |v| v as f64 / 100.0)),
        };
        Ok(Vector {
            values,
            valid: vector.valid,
        })
    }

    /// `and` and `or` in three-valued logic. `deciding` is the value of either
    /// side that settles the result.
    fn logic(&self, left: &Expr, right: &Expr, deciding: u8) -> Result<Vector<'a>> {
        let left = self.eval(left)?;
        let right = if right.can_fail() {
            let count = self.rows.count();
            let decided = match &left.valid {
                Some(valid) => zip(left.bools(), valid, |v, valid| (v ^ deciding ^ 1) & valid),
                None => map(left.bools(), |v| v ^ deciding ^ 1),
            };
            let open = map(&decided, |decided| decided ^ 1).into_vec(count);
            self.eval_where(right, &open)?
        } else {
            self.eval(right)?
        };
        if left.valid.is_none() && right.valid.is_none() {
            let values = if deciding == 0 {
                zip(left.bools(), right.bools(), |a, b| a & b)
            } else {
                zip(left.bools(), right.bools(), |a, b| a | b)
            };
            return Ok(Vector::new(Values::Bool(values)));
        }
        // Two masks for each side: that it decides, and that it does not.
        let one = Slice::Same(1);
        let sides = [&left, &right].map(|side| {
            let valid = side.valid.as_ref().unwrap_or(&one);
            (
                zip(side.bools(), valid, |v, valid| (v ^ deciding ^ 1) & valid),
                zip(side.bools(), valid, |v, valid| (v ^ deciding) & valid),
            )
        });
        let decided = zip(&sides[0].0, &sides[1].0, |a, b| a | b);
        let open = zip(&sides[0].1, &sides[1].1, |a, b| a & b);
        let values = map(&decided, |decided| decided ^ deciding ^ 1);
        Ok(Vector {
            values: Values::Bool(values),
            valid: Some(zip(&decided, &open, |a, b| a | b)),
        })
    }

    fn arithmetic(&self, op: ArithOp, ty: Type, left: &Expr, right: &Expr) -> Result<Vector<'a>> {
        let count = self.rows.count();
        if op == ArithOp::Mul && ty == Type::Dec {
            // An int that was only converted for this product.
            let (int, dec) = match (&left.kind, &right.kind) {
                (ExprKind::Convert(int), _) => (int, right),
                (_, ExprKind::Convert(int)) => (int, left),
                _ => return self.arithmetic_values(op, ty, left, right),
            };
            let (int, dec) = (self.eval(int)?, self.eval(dec)?);
            let valid = both(
                int.valid.as_ref().map(copy_slice),
                dec.valid.as_ref().map(copy_slice),
            );
            // The int alone must fit when the dec is null too.
            let values = checked(int.ints(), dec.ints(), &valid, count, multiply_int_dec)?;
            if dec.valid.is_some() {
                checked(
                    int.ints(),
                    &Slice::Same(100i64),
                    &int.valid,
                    count,
                    i64::overflowing_mul,
                )?;
            }
            return Ok(Vector {
                values: Values::Int(values),
                valid,
            });
        }
        self.arithmetic_values(op, ty, left, right)
    }

    fn arithmetic_values(
        &self,
        op: ArithOp,
        ty: Type,
        left: &Expr,
        right: &Expr,
    ) -> Result<Vector<'a>> {
        let count = self.rows.count();
        let (left, right) = (self.eval(left)?, self.eval(right)?);
        let mut valid = both(left.valid, right.valid);
        let values = match (&left.values, &right.values) {
            (Values::Int(a), Values::Int(b)) => Values::Int(match (op, ty) {
                (ArithOp::Add, Type::Date) => checked(a, b, &valid, count, |a, b| {
                    date_or_overflow(a.overflowing_add(b))
                })?,
                (ArithOp::Sub, Type::Date) => checked(a, b, &valid, count, |a, b| {
                    date_or_overflow(a.overflowing_sub(b))
                })?,
                (ArithOp::Add, _) => checked(a, b, &valid, count, i64::overflowing_add)?,
                (ArithOp::Sub, _) => checked(a, b, &valid, count, i64::overflowing_sub)?,
                (ArithOp::Mul, Type::Dec) => checked(a, b, &valid, count, multiply_dec)?,
                (ArithOp::Mul, _) => checked(a, b, &valid, count, i64::overflowing_mul)?,
                (ArithOp::Rem | ArithOp::Div, _) => {
                    valid = both(valid, Some(map(b, |b| u8::from(b != 0))));
                    zip(a, b, |a, b| if b == 0 { 0 } else { a.wrapping_rem(b) })
                }
            }),
            (Values::Float(a), Values::Float(b)) => Values::Float(match op {
                ArithOp::Add => checked(a, b, &valid, count, |a, b| finite_or_overflow(a + b))?,
                ArithOp::Sub => checked(a, b, &valid, count, |a, b| finite_or_overflow(a - b))?,
                ArithOp::Mul => checked(a, b, &valid, count, |a, b| finite_or_overflow(a * b))?,
                ArithOp::Div | ArithOp::Rem => {
                    let has_zero = match b.as_slice() {
                        Some(b) => b.contains(&0.0),
                        None => b.get(0) == 0.0,
                    };
                    if has_zero {
                        valid = both(valid, Some(map(b, |b| u8::from(b != 0.0))));
                    }
                    checked(a, b, &valid, count, |a, b| finite_or_overflow(a / b))?
                }
            }),
            (Values::Str(a), Values::Str(b)) => {
                Values::Str(zip(a, b, |a, b| self.arena.concat(&[a, b])))
            }
            _ => unreachable!("the types are checked before any row is read"),
        };
        Ok(Vector { values, valid })
    }

    /// Calls a function that is null when any argument is.
    fn call(&self, function: Function, arguments: &[Expr]) -> Result<Vector<'a>> {
        let count = self.rows.count();
        let arena = self.arena;
        let first = self.eval(&arguments[0])?;
        let second = arguments
            .get(1)
            .map(|argument| self.eval(argument))
            .transpose()?;
        let third = arguments
            .get(2)
            .map(|argument| self.eval(argument))
            .transpose()?;
        let mut valid = first.valid.as_ref().map(copy_slice);
        for other in [&second, &third].into_iter().flatten() {
            valid = both(valid, other.valid.as_ref().map(copy_slice));
        }
        let other = |vector: &'_ Option<Vector<'a>>, index: usize| -> &'a str {
            vector
                .as_ref()
                .map_or("", |vector| vector.texts().get(index))
        };
        let number = |vector: &Option<Vector<'a>>, index: usize| -> i64 {
            vector.as_ref().map_or(0, |vector| vector.ints().get(index))
        };

        let values = match function {
            Function::Year => Values::Int(map(first.ints(), |d| date::to_civil(d).0)),
            Function::Month => Values::Int(map(first.ints(), |d| date::to_civil(d).1)),
            Function::Day => Values::Int(map(first.ints(), |d| date::to_civil(d).2)),
            Function::Weekday => Values::Int(map(first.ints(), date::weekday)),
            Function::MonthStart => Values::Int(map(first.ints(), date::month_start)),
            Function::Length => Values::Int(map(first.texts(), |s| s.chars().count() as i64)),
            Function::Lower => Values::Str(map(first.texts(), |s| {
                if !s.bytes().any(|b| b.is_ascii_uppercase()) {
                    return s;
                }
                arena.ascii_case(s, |b| b.to_ascii_lowercase())
            })),
            Function::Upper => Values::Str(map(first.texts(), |s| {
                if !s.bytes().any(|b| b.is_ascii_lowercase()) {
                    return s;
                }
                arena.ascii_case(s, |b| b.to_ascii_uppercase())
            })),
            Function::Substr => {
                let texts = first.texts();
                let bounds = [&second, &third].map(|bound| match bound {
                    Some(Vector {
                        values: Values::Int(Slice::Same(value)),
                        ..
                    }) => Some(*value),
                    _ => None,
                });
                if let [Some(start), Some(length)] = bounds {
                    let values = Values::Str(map(texts, |s| substring(s, start, length)));
                    return Ok(Vector { values, valid });
                }
                Values::Str(Slice::Owned(
                    (0..count)
                        .map(|i| substring(texts.get(i), number(&second, i), number(&third, i)))
                        .collect(),
                ))
            }
            Function::Contains => {
                let texts = first.texts();
                let found = match second.as_ref().map(Vector::texts) {
                    Some(Slice::Same(needle)) => {
                        let finder = memchr::memmem::Finder::new(needle.as_bytes());
                        map(texts, |s| u8::from(finder.find(s.as_bytes()).is_some()))
                    }
                    _ => Slice::Owned(
                        (0..count)
                            .map(|i| u8::from(texts.get(i).contains(other(&second, i))))
                            .collect(),
                    ),
                };
                Values::Bool(found)
            }
            Function::StartsWith => Values::Bool(zip(
                first.texts(),
                second
                    .as_ref()
                    .map(Vector::texts)
                    .unwrap_or(&Slice::Same("")),
                |s, t| u8::from(s.starts_with(t)),
            )),
            Function::EndsWith => Values::Bool(zip(
                first.texts(),
                second
                    .as_ref()
                    .map(Vector::texts)
                    .unwrap_or(&Slice::Same("")),
                |s, t| u8::from(s.ends_with(t)),
            )),
            Function::Replace => {
                let texts = first.texts();
                Values::Str(Slice::Owned(
                    (0..count)
                        .map(|i| replace(texts.get(i), other(&second, i), other(&third, i), arena))
                        .collect(),
                ))
            }
            Function::Text => Values::Str(match &first.values {
                Values::Str(texts) => copy_slice(texts),
                Values::Bool(v) => map(v, |v| if v != 0 { "true" } else { "false" }),
                Values::Float(v) => map(v, |v| {
                    arena.ascii(format::FLOAT_LEN, |out| format::push_float(out, v))
                }),
                Values::Int(v) => match arguments[0].ty {
                    Type::Dec => map(v, |v| {
                        arena.ascii(format::DEC_LEN, |out| format::push_dec(out, v))
                    }),
                    Type::Date => map(v, |v| {
                        arena.ascii(format::DATE_LEN, |out| format::push_date(out, v))
                    }),
                    _ => map(v, |v| {
                        arena.ascii(format::INT_LEN, |out| format::push_int(out, v))
                    }),
                },
            }),
            Function::ToInt => Values::Int(match &first.values {
                Values::Float(v) => {
                    // The bounds are exact: 2^63 is the first float that is
                    // too large.
                    let limit = -(i64::MIN as f64);
                    checked(v, &Slice::Same(()), &valid, count, |v, ()| {
                        (v as i64, !(-limit..limit).contains(&v))
                    })?
                }
                Values::Int(v) if arguments[0].ty == Type::Dec => map(v, |v| v / 100),
                _ => copy_slice(first.ints()),
            }),
            Function::Abs => match &first.values {
                Values::Int(v) => {
                    Values::Int(checked(v, &Slice::Same(()), &valid, count, |v, ()| {
                        v.overflowing_abs()
                    })?)
                }
                _ => Values::Float(map(first.floats(), f64::abs)),
            },
            Function::Sqrt => {
                let values = first.floats();
                valid = both(valid, Some(map(values, |v| u8::from(v >= 0.0))));
                Values::Float(map(values, |v| if v < 0.0 { 0.0 } else { v.sqrt() }))
            }
            Function::Least | Function::Greatest => {
                let Some(second) = &second else {
                    unreachable!("the call has two arguments")
                };
                let op = if function == Function::Least {
                    CompareOp::Lt
                } else {
                    CompareOp::Gt
                };
                let replaces = compare_values(op, &second.values, &first.values);
                let mask = replaces.into_vec(count);
                let mut result = choose(&mask, second, &first);
                result.valid = valid;
                return Ok(result);
            }
            Function::Coalesce | Function::If => unreachable!("these do not run all arguments"),
        };
        Ok(Vector { values, valid })
    }
}

fn copy_slice<'a, T: Copy>(slice: &Slice<'a, T>) -> Slice<'a, T> {
    match slice {
        Slice::Same(value) => Slice::Same(*value),
        Slice::Borrowed(values) => Slice::Borrowed(values),
        Slice::Owned(values) => Slice::Owned(values.clone()),
    }
}
