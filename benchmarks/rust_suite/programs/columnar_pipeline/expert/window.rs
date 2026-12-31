//! The window functions.

use crate::aggregate::aggregate;
use crate::bind::WindowFunction;
use crate::error::{Error, Result};
use crate::eval::evaluate;
use crate::exec::pick;
use crate::expr::finite;
use crate::keys::{whole, Groups};
use crate::plan::Key;
use crate::sort::{compare_rows, sort_rows};
use crate::value::{Column, Data, Picked, Values, Vector, NO_ROW};

/// The columns of some window functions over the same partitions.
pub fn window_columns(
    functions: &[(usize, WindowFunction)],
    columns: &[Column],
    partitions: &Groups,
    order: &[Key],
) -> Result<Vec<Column>> {
    let rows = partitions.of.len();
    let count = partitions.first_rows.len().max(1);
    let sorted = sort_rows(columns, rows, Some((&partitions.of, count)), order, None);
    let window = Window {
        columns,
        partitions,
        count,
        order,
        sorted,
    };
    functions
        .iter()
        .map(|(_, function)| window.run(function))
        .collect()
}

struct Window<'a> {
    columns: &'a [Column],
    partitions: &'a Groups,
    /// The number of partitions, at least 1.
    count: usize,
    order: &'a [Key],
    /// The rows by partition, and in their order in each.
    sorted: Vec<u32>,
}

impl Window<'_> {
    /// The rows of each partition in their order.
    fn each(&self) -> impl Iterator<Item = &[u32]> {
        let of = &self.partitions.of;
        self.sorted
            .chunk_by(|a, b| of[*a as usize] == of[*b as usize])
    }

    fn run(&self, function: &WindowFunction) -> Result<Column> {
        let rows = self.sorted.len();
        match function {
            WindowFunction::RowNumber => {
                let mut numbers = vec![0; rows];
                for partition in self.each() {
                    for (number, row) in (1..).zip(partition) {
                        numbers[*row as usize] = number;
                    }
                }
                Ok(Column::new(Data::Int(numbers), None))
            }
            WindowFunction::Rank => {
                let keys: Vec<Vector> = self
                    .order
                    .iter()
                    .map(|key| whole(&self.columns[key.column], rows))
                    .collect();
                let mut ranks = vec![0; rows];
                for partition in self.each() {
                    let mut rank = 1;
                    let mut before = partition[0] as usize;
                    for (number, row) in (1..).zip(partition) {
                        let row = *row as usize;
                        if keys
                            .iter()
                            .any(|key| compare_rows(key, before, row).is_ne())
                        {
                            rank = number;
                        }
                        ranks[row] = rank;
                        before = row;
                    }
                }
                Ok(Column::new(Data::Int(ranks), None))
            }
            WindowFunction::RunningSum(argument) => {
                let values = evaluate(argument, self.columns, rows)?;
                let vector = whole(&values, rows);
                match &vector.values {
                    Values::Float(values) => {
                        let sums =
                            self.running(&vector, |row| values.get(row), |a, b| finite(a + b));
                        sums.map(|(sums, valid)| Column::new(Data::Float(sums), Some(valid)))
                    }
                    _ => {
                        let values = vector.ints();
                        let add = |a: i64, b| a.checked_add(b).ok_or(Error::Overflow);
                        let sums = self.running(&vector, |row| values.get(row), add);
                        sums.map(|(sums, valid)| Column::new(Data::Int(sums), Some(valid)))
                    }
                }
            }
            WindowFunction::Shift(argument, distance) => {
                let values = evaluate(argument, self.columns, rows)?;
                let mut from = vec![NO_ROW; rows];
                let steps = usize::try_from(distance.unsigned_abs()).unwrap_or(usize::MAX);
                for partition in self.each().filter(|partition| steps < partition.len()) {
                    let kept = partition.len() - steps;
                    let (earlier, later) = (&partition[..kept], &partition[steps..]);
                    let (to, source) = if *distance < 0 {
                        (later, earlier)
                    } else {
                        (earlier, later)
                    };
                    for (row, other) in to.iter().zip(source) {
                        from[*row as usize] = *other;
                    }
                }
                let picked = Picked {
                    rows: from,
                    has_missing: true,
                };
                Ok(pick(&[values], &picked.into()).remove(0))
            }
            WindowFunction::Total(sum) => {
                let totals = aggregate(sum, self.columns, &self.partitions.of, self.count)?;
                let of = Picked::new(self.partitions.of.clone());
                Ok(pick(&[totals], &of).remove(0))
            }
        }
    }

    /// The sum up to each row, and whether there was a value by then.
    fn running<T: Copy + Default>(
        &self,
        vector: &Vector,
        value: impl Fn(usize) -> T,
        add: impl Fn(T, T) -> Result<T>,
    ) -> Result<(Vec<T>, Vec<u8>)> {
        let mut sums = vec![T::default(); self.sorted.len()];
        let mut valid = vec![0; self.sorted.len()];
        for partition in self.each() {
            let mut sum = None;
            for row in partition {
                let row = *row as usize;
                if vector.is_valid(row) {
                    let value = value(row);
                    sum = Some(sum.map_or(Ok(value), |sum| add(sum, value))?);
                }
                if let Some(sum) = sum {
                    sums[row] = sum;
                    valid[row] = 1;
                }
            }
        }
        Ok((sums, valid))
    }
}
