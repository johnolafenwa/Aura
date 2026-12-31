//! The aggregate functions.

use std::collections::HashSet;

use crate::bind::{Aggregate, AggregateFunction};
use crate::error::{Error, Result};
use crate::exec::Batch;
use crate::expr::finite;
use crate::value::{Column, Type, Value};

/// The aggregate of each group, where `group_of` has the group of each row.
pub fn aggregate(
    item: &Aggregate,
    batch: &Batch,
    group_of: &[usize],
    groups: usize,
) -> Result<Column> {
    let mut states: Vec<State> = (0..groups).map(|_| State::new(item)).collect();
    match &item.argument {
        None => {
            for &group in group_of {
                states[group].add(Value::Null);
            }
        }
        Some(argument) => {
            for (row, &group) in group_of.iter().enumerate() {
                let value = argument.eval(&batch.columns, row)?;
                if !value.is_null() {
                    states[group].add(value);
                }
            }
        }
    }
    let argument_ty = item.argument.as_ref().map_or(Type::Int, |argument| argument.ty);
    let mut column = Column::with_capacity(item.ty, groups);
    for state in states {
        column.push(state.finish(argument_ty)?);
    }
    Ok(column)
}

/// The progress of one aggregate in one group.
enum State {
    Count(i64),
    Distinct(HashSet<Value>),
    /// Exact sums of ints and hundredths, which cannot overflow 128 bits.
    Sum { sum: i128, count: i64, average: bool },
    FloatSum { sum: f64, count: i64, average: bool },
    Min(Value),
    Max(Value),
    First(Value),
    Last(Value),
}

impl State {
    fn new(item: &Aggregate) -> State {
        let float = item.argument.as_ref().is_some_and(|argument| argument.ty == Type::Float);
        let average = item.function == AggregateFunction::Avg;
        match item.function {
            AggregateFunction::Count => State::Count(0),
            AggregateFunction::Distinct => State::Distinct(HashSet::new()),
            AggregateFunction::Sum | AggregateFunction::Avg if float => {
                State::FloatSum { sum: 0.0, count: 0, average }
            }
            AggregateFunction::Sum | AggregateFunction::Avg => {
                State::Sum { sum: 0, count: 0, average }
            }
            AggregateFunction::Min => State::Min(Value::Null),
            AggregateFunction::Max => State::Max(Value::Null),
            AggregateFunction::First => State::First(Value::Null),
            AggregateFunction::Last => State::Last(Value::Null),
        }
    }

    /// Adds a value, which is null only for `count()`.
    fn add(&mut self, value: Value) {
        match self {
            State::Count(count) => *count += 1,
            State::Distinct(seen) => {
                seen.insert(value);
            }
            State::Sum { sum, count, .. } => {
                if let Value::Int(v) = value {
                    *sum += i128::from(v);
                    *count += 1;
                }
            }
            State::FloatSum { sum, count, .. } => {
                if let Value::Float(v) = value {
                    *sum += v;
                    *count += 1;
                }
            }
            State::Min(best) => {
                if best.is_null() || value < *best {
                    *best = value;
                }
            }
            State::Max(best) => {
                if best.is_null() || value > *best {
                    *best = value;
                }
            }
            State::First(first) => {
                if first.is_null() {
                    *first = value;
                }
            }
            State::Last(last) => *last = value,
        }
    }

    /// The result, for an argument of type `ty`.
    fn finish(self, ty: Type) -> Result<Value> {
        match self {
            State::Count(count) => Ok(Value::Int(count)),
            State::Distinct(seen) => Ok(Value::Int(seen.len() as i64)),
            State::Sum { count: 0, .. } | State::FloatSum { count: 0, .. } => Ok(Value::Null),
            State::Sum { sum, count, average: true } => {
                let sum = if ty == Type::Dec { sum as f64 / 100.0 } else { sum as f64 };
                finite(sum / count as f64)
            }
            State::Sum { sum, .. } => {
                i64::try_from(sum).map(Value::Int).map_err(|_| Error::Overflow)
            }
            State::FloatSum { sum, count, average } => {
                finite(if average { sum / count as f64 } else { sum })
            }
            State::Min(value) | State::Max(value) | State::First(value) | State::Last(value) => {
                Ok(value)
            }
        }
    }
}
