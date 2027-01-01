//! Turns key columns into small numbers, so that grouping and joining work on
//! arrays instead of values.

use crate::hash::{IntNumbers, TextNumbers};
use crate::simd::simd_fn;
use crate::value::{Column, Rows, Values, Vector, NO_ROW};

/// A number below `count` for each row. Equal values have equal numbers, and
/// nulls have one of their own.
pub struct Codes {
    pub of: Vec<u32>,
    pub count: usize,
    /// The number that stands for null, if there may be nulls.
    pub null: Option<u32>,
}

/// A table with one entry for each number may be this large.
fn table_limit(rows: usize) -> u64 {
    4 * rows as u64 + 4_096
}

simd_fn! {
    fn smallest_and_largest(values: &[i64]) -> (i64, i64) {
        values.iter().fold((i64::MAX, i64::MIN), |(low, high), v| (low.min(*v), high.max(*v)))
    }
}

/// The range of the values that are not null, if there are any.
fn range(vector: &Vector, values: &[i64]) -> Option<(i64, i64)> {
    let (low, high) = match &vector.valid {
        None => smallest_and_largest(values),
        Some(_) => values
            .iter()
            .enumerate()
            .filter(|(row, _)| vector.is_valid(*row))
            .fold((i64::MAX, i64::MIN), |(low, high), (_, v)| {
                (low.min(*v), high.max(*v))
            }),
    };
    (low <= high).then_some((low, high))
}

pub fn whole(column: &Column, rows: usize) -> Vector<'_> {
    column.read(Rows::Range {
        start: 0,
        count: rows,
    })
}

/// Equal floats have equal bits after this, also 0.0 and -0.0.
fn float_bits(value: f64) -> u64 {
    (value + 0.0).to_bits()
}

pub fn codes(column: &Column, rows: usize) -> Codes {
    if let Some(picked) = &column.picked {
        // Each entry of a dictionary needs only one look.
        if column.block.len() <= rows {
            let entries = Column {
                block: column.block.clone(),
                picked: None,
            };
            let mut entries = codes(&entries, column.block.len());
            let null = entries.null.unwrap_or(entries.count as u32);
            if picked.has_missing {
                entries.count = entries.count.max(null as usize + 1);
                entries.null = Some(null);
                let code = |row: &u32| entries.of.get(*row as usize).copied().unwrap_or(null);
                entries.of = picked.rows[..rows].iter().map(code).collect();
            } else {
                entries.of = picked.rows[..rows]
                    .iter()
                    .map(|row| entries.of[*row as usize])
                    .collect();
            }
            return entries;
        }
    }

    let vector = whole(column, rows);
    let has_nulls = vector.valid.is_some();
    let (mut of, count): (Vec<u32>, usize) = match &vector.values {
        Values::Int(values) => {
            let values = values.to_slice(rows);
            let (low, high) = range(&vector, &values).unwrap_or((0, 0));
            let span = high.wrapping_sub(low) as u64;
            if span < table_limit(rows) {
                let of = values.iter().map(|v| v.wrapping_sub(low) as u32).collect();
                (of, span as usize + 1)
            } else {
                let mut numbers = IntNumbers::new();
                (
                    values.iter().map(|v| numbers.number(*v as u64)).collect(),
                    numbers.count(),
                )
            }
        }
        Values::Bool(values) => (
            values
                .to_slice(rows)
                .iter()
                .map(|v| u32::from(*v))
                .collect(),
            2,
        ),
        Values::Float(values) => {
            let mut numbers = IntNumbers::new();
            let values = values.to_slice(rows);
            (
                values
                    .iter()
                    .map(|v| numbers.number(float_bits(*v)))
                    .collect(),
                numbers.count(),
            )
        }
        Values::Str(values) => {
            let mut numbers = TextNumbers::new();
            (numbers.number_all(&values.to_slice(rows)), numbers.len())
        }
    };
    if !has_nulls {
        return Codes {
            of,
            count,
            null: None,
        };
    }
    let null = count as u32;
    for (row, code) in of.iter_mut().enumerate() {
        if !vector.is_valid(row) {
            *code = null;
        }
    }
    Codes {
        of,
        count: count + 1,
        null: Some(null),
    }
}

/// Numbers the pairs of two codes.
fn combine(mut first: Codes, second: &Codes, rows: usize) -> Codes {
    let width = second.count as u64;
    let count = first.count as u64 * width;
    let pairs = first.of.iter_mut().zip(&second.of);
    if count <= table_limit(rows) {
        pairs.for_each(|(a, b)| *a = *a * width as u32 + b);
        return Codes {
            of: first.of,
            count: count as usize,
            null: None,
        };
    }
    let mut numbers = IntNumbers::new();
    pairs.for_each(|(a, b)| *a = numbers.number(u64::from(*a) * width + u64::from(*b)));
    Codes {
        of: first.of,
        count: numbers.count(),
        null: None,
    }
}

/// Which group each row is in. Groups are numbered in order of appearance.
pub struct Groups {
    pub of: Vec<u32>,
    /// The first row of each group.
    pub first_rows: Vec<u32>,
}

/// Groups rows with equal keys. Without keys all rows are one group.
pub fn group<'a>(keys: impl IntoIterator<Item = &'a Column>, rows: usize) -> Groups {
    let mut combined: Option<Codes> = None;
    for key in keys {
        let next = codes(key, rows);
        combined = Some(match combined {
            None => next,
            Some(first) => combine(first, &next, rows),
        });
    }
    let Some(Codes { mut of, count, .. }) = combined else {
        return Groups {
            of: vec![0; rows],
            first_rows: Vec::new(),
        };
    };
    let mut numbers = vec![NO_ROW; count];
    let mut first_rows = Vec::new();
    for (row, code) in of.iter_mut().enumerate() {
        let number = &mut numbers[*code as usize];
        if *number == NO_ROW {
            *number = first_rows.len() as u32;
            first_rows.push(row as u32);
        }
        *code = *number;
    }
    Groups { of, first_rows }
}

/// Numbers for the keys of both sides of a join, with `NO_ROW` for a null and
/// for a left key that the right side does not have.
pub struct JoinCodes {
    pub left: Vec<u32>,
    pub right: Vec<u32>,
    pub count: usize,
}

pub fn join_codes(left: &Column, left_rows: usize, right: &Column, right_rows: usize) -> JoinCodes {
    if let Some(picked) = &left.picked {
        // Each entry of a dictionary needs only one look.
        if left.block.len() <= left_rows {
            let entries = Column {
                block: left.block.clone(),
                picked: None,
            };
            let codes = join_codes(&entries, left.block.len(), right, right_rows);
            let code = |row: &u32| codes.left.get(*row as usize).copied().unwrap_or(NO_ROW);
            return JoinCodes {
                left: picked.rows[..left_rows].iter().map(code).collect(),
                ..codes
            };
        }
    }
    let left = whole(left, left_rows);
    let right = whole(right, right_rows);
    match (&left.values, &right.values) {
        (Values::Int(a), Values::Int(b)) => {
            let (a, b) = (a.to_slice(left_rows), b.to_slice(right_rows));
            let (low, high) = range(&right, &b).unwrap_or((0, 0));
            let span = high.wrapping_sub(low) as u64;
            if span < table_limit(right_rows) {
                let code = |v: &i64| {
                    let offset = v.wrapping_sub(low) as u64;
                    if offset <= span {
                        offset as u32
                    } else {
                        NO_ROW
                    }
                };
                return JoinCodes {
                    left: without_nulls(a.iter().map(code).collect(), &left),
                    right: without_nulls(b.iter().map(code).collect(), &right),
                    count: span as usize + 1,
                };
            }
            number_join(
                &left,
                &right,
                a.iter().map(|v| *v as u64),
                b.iter().map(|v| *v as u64),
            )
        }
        (Values::Bool(a), Values::Bool(b)) => JoinCodes {
            left: without_nulls(
                a.to_slice(left_rows)
                    .iter()
                    .map(|v| u32::from(*v))
                    .collect(),
                &left,
            ),
            right: without_nulls(
                b.to_slice(right_rows)
                    .iter()
                    .map(|v| u32::from(*v))
                    .collect(),
                &right,
            ),
            count: 2,
        },
        (Values::Float(a), Values::Float(b)) => {
            let (a, b) = (a.to_slice(left_rows), b.to_slice(right_rows));
            let bits = |v: &f64| float_bits(*v);
            number_join(&left, &right, a.iter().map(bits), b.iter().map(bits))
        }
        (Values::Str(a), Values::Str(b)) => {
            let (a, b) = (a.to_slice(left_rows), b.to_slice(right_rows));
            let mut numbers = TextNumbers::new();
            let b = numbers.number_all(&b);
            let a = numbers.get_all(&a);
            JoinCodes {
                left: without_nulls(a, &left),
                right: without_nulls(b, &right),
                count: numbers.len(),
            }
        }
        _ => unreachable!("the plan checks the types of join keys"),
    }
}

fn number_join(
    left: &Vector,
    right: &Vector,
    left_keys: impl Iterator<Item = u64>,
    right_keys: impl Iterator<Item = u64>,
) -> JoinCodes {
    let mut numbers = IntNumbers::new();
    let b = right_keys.map(|key| numbers.number(key)).collect();
    let a = left_keys
        .map(|key| numbers.get(key).unwrap_or(NO_ROW))
        .collect();
    JoinCodes {
        left: without_nulls(a, left),
        right: without_nulls(b, right),
        count: numbers.count(),
    }
}

fn without_nulls(mut codes: Vec<u32>, vector: &Vector) -> Vec<u32> {
    if vector.valid.is_some() {
        for (row, code) in codes.iter_mut().enumerate() {
            if !vector.is_valid(row) {
                *code = NO_ROW;
            }
        }
    }
    codes
}

/// Numbers the pairs of two key columns.
pub fn combine_joins(first: JoinCodes, second: &JoinCodes) -> JoinCodes {
    let pair = |(a, b): (&u32, &u32)| {
        (*a != NO_ROW && *b != NO_ROW).then(|| u64::from(*a) * second.count as u64 + u64::from(*b))
    };
    let mut numbers = IntNumbers::new();
    let right = first.right.iter().zip(&second.right).map(pair);
    let right = right
        .map(|key| key.map_or(NO_ROW, |key| numbers.number(key)))
        .collect();
    let left = first.left.iter().zip(&second.left).map(pair);
    let left = left
        .map(|key| key.and_then(|key| numbers.get(key)).unwrap_or(NO_ROW))
        .collect();
    JoinCodes {
        left,
        right,
        count: numbers.count(),
    }
}
