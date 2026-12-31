//! The window functions. The rows are put in the order of their partitions
//! first, so that each partition is a run of places in that order.

use crate::aggregate::sum;
use crate::bind::WindowFunction;
use crate::error::{Error, Result};
use crate::exec::Batch;
use crate::expr::finite;
use crate::groups::Groups;
use crate::plan::Key;
use crate::value::Column;

/// The rows of a batch in partitions.
pub struct Frame {
    partitions: Groups,
    /// The rows in order, partition after partition.
    order: Vec<usize>,
    /// The number of the order key of each row, for ties.
    ties: Groups,
}

impl Frame {
    pub fn new(batch: &Batch, by: &[usize], order: &[Key]) -> Frame {
        let partitions = Groups::of_rows(&batch.columns, by, batch.rows);
        let mut rows = batch.sorted(order);
        rows.sort_by_key(|&row| partitions.group_of[row]);
        let keys: Vec<usize> = order.iter().map(|key| key.column).collect();
        let ties = Groups::of_rows(&batch.columns, &keys, batch.rows);
        Frame {
            partitions,
            order: rows,
            ties,
        }
    }

    /// Whether a partition starts at a place of the order.
    fn starts_at(&self, place: usize) -> bool {
        let partition = |place: usize| self.partitions.group_of[self.order[place]];
        place == 0 || partition(place) != partition(place - 1)
    }

    /// The running sum of `values` in every partition.
    fn running_sum<T: Copy + Default>(
        &self,
        values: &[Option<T>],
        add: impl Fn(T, T) -> Result<T>,
    ) -> Result<Vec<Option<T>>> {
        let mut results = vec![None; self.order.len()];
        let mut sum = None;
        for (place, &row) in self.order.iter().enumerate() {
            if self.starts_at(place) {
                sum = None;
            }
            if let Some(value) = values[row] {
                sum = Some(add(sum.unwrap_or_default(), value)?);
            }
            results[row] = sum;
        }
        Ok(results)
    }
}

/// The value of a window function for every row.
pub fn window_column(function: &WindowFunction, batch: &Batch, frame: &Frame) -> Result<Column> {
    Ok(match function {
        WindowFunction::RowNumber => {
            let mut results = vec![None; batch.rows];
            let mut number = 0;
            for (place, &row) in frame.order.iter().enumerate() {
                number = if frame.starts_at(place) {
                    1
                } else {
                    number + 1
                };
                results[row] = Some(number);
            }
            Column::Int(results)
        }
        WindowFunction::Rank => {
            let mut results = vec![None; batch.rows];
            let (mut number, mut rank) = (0, 0);
            for (place, &row) in frame.order.iter().enumerate() {
                if frame.starts_at(place) {
                    (number, rank) = (0, 1);
                } else if frame.ties.group_of[row] != frame.ties.group_of[frame.order[place - 1]] {
                    rank = number + 1;
                }
                number += 1;
                results[row] = Some(rank);
            }
            Column::Int(results)
        }
        WindowFunction::RunningSum(argument) => match &*batch.evaluate(argument)? {
            Column::Int(values) => Column::Int(
                frame.running_sum(values, |a: i64, b| a.checked_add(b).ok_or(Error::Overflow))?,
            ),
            Column::Float(values) => {
                Column::Float(frame.running_sum(values, |a, b| finite(a + b))?)
            }
            _ => unreachable!("only numbers are added"),
        },
        WindowFunction::Shift(argument, distance) => {
            let values = batch.evaluate(argument)?;
            let mut sources = vec![None; batch.rows];
            for (place, &row) in frame.order.iter().enumerate() {
                let other = (place as i64).checked_add(*distance);
                let other = other.and_then(|other| frame.order.get(usize::try_from(other).ok()?));
                let partition = frame.partitions.group_of[row];
                sources[row] = other
                    .copied()
                    .filter(|&other| frame.partitions.group_of[other] == partition);
            }
            values.take_or_null(&sources)
        }
        WindowFunction::Total(item) => {
            let argument = item.argument.as_ref().expect("total has an argument");
            let totals = sum(&*batch.evaluate(argument)?, &frame.partitions)?;
            totals.take(&frame.partitions.group_of)
        }
    })
}
