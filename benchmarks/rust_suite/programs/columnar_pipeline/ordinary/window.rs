//! The window functions.

use crate::aggregate::aggregate;
use crate::ast::ArithOp;
use crate::bind::WindowFunction;
use crate::error::Result;
use crate::exec::Batch;
use crate::expr::arithmetic;
use crate::plan::Key;
use crate::value::{Column, Value};

/// The value of a window function for every row. `partitions` has the rows of
/// each partition in their order.
pub fn window_column(
    function: &WindowFunction,
    batch: &Batch,
    partitions: &[Vec<usize>],
    order: &[Key],
) -> Result<Column> {
    let mut results = vec![Value::Null; batch.rows];
    match function {
        WindowFunction::RowNumber => {
            for partition in partitions {
                for (position, &row) in partition.iter().enumerate() {
                    results[row] = Value::Int(position as i64 + 1);
                }
            }
        }
        WindowFunction::Rank => {
            for partition in partitions {
                let mut first_equal = 0;
                for (position, &row) in partition.iter().enumerate() {
                    if batch.compare(order, partition[first_equal], row).is_ne() {
                        first_equal = position;
                    }
                    results[row] = Value::Int(first_equal as i64 + 1);
                }
            }
        }
        WindowFunction::RunningSum(argument) => {
            let values = batch.evaluate(argument)?;
            for partition in partitions {
                let mut sum = Value::Null;
                for &row in partition {
                    let value = values.get(row);
                    if sum.is_null() {
                        sum = value;
                    } else if !value.is_null() {
                        sum = arithmetic(ArithOp::Add, argument.ty, argument.ty, sum, value)?;
                    }
                    results[row] = sum.clone();
                }
            }
        }
        WindowFunction::Shift(argument, distance) => {
            let values = batch.evaluate(argument)?;
            for partition in partitions {
                for (position, &row) in partition.iter().enumerate() {
                    let other = (position as i64).checked_add(*distance);
                    let other = other.and_then(|other| partition.get(usize::try_from(other).ok()?));
                    if let Some(&other) = other {
                        results[row] = values.get(other);
                    }
                }
            }
        }
        WindowFunction::Total(sum) => {
            let mut group_of = vec![0; batch.rows];
            for (group, partition) in partitions.iter().enumerate() {
                for &row in partition {
                    group_of[row] = group;
                }
            }
            let totals = aggregate(sum, batch, &group_of, partitions.len())?;
            for (row, group) in group_of.into_iter().enumerate() {
                results[row] = totals.get(group);
            }
        }
    }
    let mut column = Column::with_capacity(function.ty(), batch.rows);
    for value in results {
        column.push(value);
    }
    Ok(column)
}
