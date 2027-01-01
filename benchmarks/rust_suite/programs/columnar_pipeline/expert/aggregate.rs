//! The aggregate functions.

use crate::bind::{Aggregate, AggregateFunction};
use crate::error::{Error, Result};
use crate::eval::{evaluate, for_each_block};
use crate::exec::pick;
use crate::expr::{finite, Expr};
use crate::hash::IntNumbers;
use crate::keys::{codes, whole};
use crate::sort::compare_rows;
use crate::value::{Arena, Column, Data, Picked, Slice, Type, Vector, NO_ROW};

/// The aggregate of each group, where `group_of` has the group of each row.
pub fn aggregate(
    item: &Aggregate,
    columns: &[Column],
    group_of: &[u32],
    groups: usize,
) -> Result<Column> {
    let Some(argument) = &item.argument else {
        let mut counts = vec![0i64; groups];
        group_of
            .iter()
            .for_each(|group| counts[*group as usize] += 1);
        return Ok(Column::new(Data::Int(counts), None));
    };
    let input = Input {
        argument,
        columns,
        group_of,
        groups,
    };
    match item.function {
        AggregateFunction::Count => input.count(),
        AggregateFunction::Distinct => input.distinct(),
        AggregateFunction::Sum if argument.ty == Type::Float => input.float_sum(false),
        AggregateFunction::Avg if argument.ty == Type::Float => input.float_sum(true),
        AggregateFunction::Sum => input.sum(),
        AggregateFunction::Avg => input.average(),
        AggregateFunction::Min | AggregateFunction::Max if argument.ty == Type::Str => {
            input.text_extreme(item.function == AggregateFunction::Max)
        }
        AggregateFunction::Min => input.extreme(false),
        AggregateFunction::Max => input.extreme(true),
        AggregateFunction::First => input.end(false),
        AggregateFunction::Last => input.end(true),
    }
}

struct Input<'a> {
    argument: &'a Expr,
    columns: &'a [Column],
    group_of: &'a [u32],
    groups: usize,
}

/// A column that is null where `counts` is 0.
fn column(data: Data, counts: &[i64]) -> Column {
    Column::new(
        data,
        Some(counts.iter().map(|count| u8::from(*count > 0)).collect()),
    )
}

/// Calls `add` with the group and the value of each row that has one.
#[inline(always)]
fn for_each_value<T: Copy>(
    vector: &Vector,
    values: &Slice<T>,
    groups: &[u32],
    mut add: impl FnMut(usize, T),
) {
    match (values.as_slice(), &vector.valid) {
        (Some(values), None) => {
            groups
                .iter()
                .zip(values)
                .for_each(|(group, value)| add(*group as usize, *value));
        }
        _ => {
            for (index, group) in groups.iter().enumerate() {
                if vector.is_valid(index) {
                    add(*group as usize, values.get(index));
                }
            }
        }
    }
}

impl Input<'_> {
    fn for_each_block(&self, mut each: impl FnMut(&Vector, &[u32])) -> Result<()> {
        let arena = Arena::default();
        let rows = self.group_of.len();
        for_each_block(
            self.argument,
            self.columns,
            rows,
            &arena,
            |start, count, vector| {
                each(vector, &self.group_of[start..start + count]);
            },
        )
    }

    fn evaluate(&self) -> Result<Column> {
        evaluate(self.argument, self.columns, self.group_of.len())
    }

    fn count(&self) -> Result<Column> {
        let mut counts = vec![0i64; self.groups];
        self.for_each_block(|vector, groups| {
            for (index, group) in groups.iter().enumerate() {
                counts[*group as usize] += i64::from(vector.is_valid(index));
            }
        })?;
        Ok(Column::new(Data::Int(counts), None))
    }

    /// Exact sums of ints and hundredths, which cannot overflow 128 bits.
    fn exact_sums(&self) -> Result<(Vec<i128>, Vec<i64>)> {
        let mut sums = vec![(0i128, 0i64); self.groups];
        self.for_each_block(|vector, groups| {
            for_each_value(vector, vector.ints(), groups, |group, value| {
                let (sum, count) = &mut sums[group];
                *sum += i128::from(value);
                *count += 1;
            });
        })?;
        Ok(sums.into_iter().unzip())
    }

    fn sum(&self) -> Result<Column> {
        let (sums, counts) = self.exact_sums()?;
        let sums = sums
            .into_iter()
            .map(|sum| i64::try_from(sum).map_err(|_| Error::Overflow));
        Ok(column(Data::Int(sums.collect::<Result<_>>()?), &counts))
    }

    fn average(&self) -> Result<Column> {
        let (sums, counts) = self.exact_sums()?;
        let scale = if self.argument.ty == Type::Dec {
            100.0
        } else {
            1.0
        };
        let averages = sums.iter().zip(&counts).map(|(sum, count)| {
            if *count == 0 {
                0.0
            } else {
                *sum as f64 / scale / *count as f64
            }
        });
        Ok(column(Data::Float(averages.collect()), &counts))
    }

    fn float_sum(&self, average: bool) -> Result<Column> {
        let mut sums = vec![0.0f64; self.groups];
        let mut counts = vec![0i64; self.groups];
        self.for_each_block(|vector, groups| {
            for_each_value(vector, vector.floats(), groups, |group, value| {
                sums[group] += value;
                counts[group] += 1;
            });
        })?;
        for (sum, count) in sums.iter_mut().zip(&counts) {
            *sum = finite(if average && *count > 0 {
                *sum / *count as f64
            } else {
                *sum
            })?;
        }
        Ok(column(Data::Float(sums), &counts))
    }

    /// The smallest or largest numbers.
    fn extreme(&self, largest: bool) -> Result<Column> {
        let mut counts = vec![0i64; self.groups];
        if self.argument.ty == Type::Float {
            let mut best = vec![0.0f64; self.groups];
            self.for_each_block(|vector, groups| {
                for_each_value(vector, vector.floats(), groups, |group, value| {
                    let best = &mut best[group];
                    let better = if largest {
                        value > *best
                    } else {
                        value < *best
                    };
                    if better || counts[group] == 0 {
                        *best = value;
                    }
                    counts[group] = 1;
                });
            })?;
            return Ok(column(Data::Float(best), &counts));
        }
        let mut best = vec![if largest { i64::MIN } else { i64::MAX }; self.groups];
        self.for_each_block(|vector, groups| {
            for_each_value(vector, vector.ints(), groups, |group, value| {
                let best = &mut best[group];
                *best = if largest {
                    value.max(*best)
                } else {
                    value.min(*best)
                };
                counts[group] = 1;
            });
        })?;
        Ok(column(Data::Int(best), &counts))
    }

    /// The smallest or largest text, as the number of a row that has it.
    fn text_extreme(&self, largest: bool) -> Result<Column> {
        let values = self.evaluate()?;
        let vector = whole(&values, self.group_of.len());
        let mut best = vec![NO_ROW; self.groups];
        for (row, group) in self.group_of.iter().enumerate() {
            let best = &mut best[*group as usize];
            if vector.is_valid(row) {
                let better = *best == NO_ROW || {
                    let ordering = compare_rows(&vector, row, *best as usize);
                    if largest {
                        ordering.is_gt()
                    } else {
                        ordering.is_lt()
                    }
                };
                if better {
                    *best = row as u32;
                }
            }
        }
        Ok(pick_best(&values, best))
    }

    /// The first or last value.
    fn end(&self, last: bool) -> Result<Column> {
        let values = self.evaluate()?;
        let vector = whole(&values, self.group_of.len());
        let mut best = vec![NO_ROW; self.groups];
        for (row, group) in self.group_of.iter().enumerate() {
            let best = &mut best[*group as usize];
            if (last || *best == NO_ROW) && vector.is_valid(row) {
                *best = row as u32;
            }
        }
        Ok(pick_best(&values, best))
    }

    fn distinct(&self) -> Result<Column> {
        let rows = self.group_of.len();
        let codes = codes(&self.evaluate()?, rows);
        let mut counts = vec![0i64; self.groups];
        let pairs = self.group_of.iter().zip(&codes.of);
        let pairs = pairs.filter(|(_, code)| Some(**code) != codes.null);
        let pairs =
            pairs.map(|(group, code)| (*group, *group as usize * codes.count + *code as usize));
        let size = self.groups as u64 * codes.count as u64;
        if size <= 64 * rows as u64 + 4_096 {
            // One bit for each group and value.
            let mut seen = vec![0u64; (size as usize).div_ceil(64)];
            for (group, pair) in pairs {
                let bit = 1 << (pair % 64);
                counts[group as usize] += i64::from(seen[pair / 64] & bit == 0);
                seen[pair / 64] |= bit;
            }
        } else {
            let mut seen = IntNumbers::new();
            for (group, pair) in pairs {
                let before = seen.count();
                seen.number(pair as u64);
                counts[group as usize] += (seen.count() - before) as i64;
            }
        }
        Ok(Column::new(Data::Int(counts), None))
    }
}

fn pick_best(values: &Column, rows: Vec<u32>) -> Column {
    let has_missing = rows.contains(&NO_ROW);
    let picked = Picked { rows, has_missing };
    pick(std::slice::from_ref(values), &picked.into()).remove(0)
}
