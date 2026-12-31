//! The aggregate functions.

use crate::bind::{Aggregate, AggregateFunction};
use crate::error::{Error, Result};
use crate::exec::Batch;
use crate::expr::finite;
use crate::groups::Groups;
use crate::value::{Column, Type};

/// The aggregate of each group.
pub fn aggregate(item: &Aggregate, batch: &Batch, groups: &Groups) -> Result<Column> {
    let Some(argument) = &item.argument else {
        let mut counts = vec![0; groups.first_rows.len()];
        for &group in &groups.group_of {
            counts[group] += 1;
        }
        return Ok(whole(counts));
    };
    let values = batch.evaluate(argument)?;
    Ok(match item.function {
        AggregateFunction::Count => whole(counts(&values, groups)),
        AggregateFunction::Distinct => {
            // Groups by the value too, and counts those groups.
            let pairs = groups.combined(&Groups::of_column(&values));
            let present: Vec<bool> = values.present().collect();
            let mut counts = vec![0; groups.first_rows.len()];
            for &first in pairs.first_rows.iter().filter(|&&first| present[first]) {
                counts[groups.group_of[first]] += 1;
            }
            whole(counts)
        }
        AggregateFunction::Sum => sum(&values, groups)?,
        AggregateFunction::Avg => average(&values, argument.ty, groups)?,
        AggregateFunction::Min => values.take_or_null(&best_rows(&values, groups, is_less)),
        AggregateFunction::Max => {
            values.take_or_null(&best_rows(&values, groups, |v, a, b| is_less(v, b, a)))
        }
        AggregateFunction::First => values.take_or_null(&end_rows(&values, groups, true)),
        AggregateFunction::Last => values.take_or_null(&end_rows(&values, groups, false)),
    })
}

fn whole(counts: Vec<i64>) -> Column {
    Column::Int(counts.into_iter().map(Some).collect())
}

/// How many values that are not null each group has.
fn counts(values: &Column, groups: &Groups) -> Vec<i64> {
    let mut counts = vec![0; groups.first_rows.len()];
    for (&group, present) in groups.group_of.iter().zip(values.present()) {
        counts[group] += i64::from(present);
    }
    counts
}

/// Exact sums of ints and hundredths, which cannot overflow 128 bits.
fn int_totals(values: &[Option<i64>], groups: &Groups) -> Vec<i128> {
    let mut totals = vec![0; groups.first_rows.len()];
    for (&group, value) in groups.group_of.iter().zip(values) {
        totals[group] += i128::from(value.unwrap_or(0));
    }
    totals
}

fn float_totals(values: &[Option<f64>], groups: &Groups) -> Vec<f64> {
    let mut totals = vec![0.0; groups.first_rows.len()];
    for (&group, value) in groups.group_of.iter().zip(values) {
        if let Some(value) = value {
            totals[group] += value;
        }
    }
    totals
}

/// The sum of each group. Only the final sums must fit their type.
pub fn sum(values: &Column, groups: &Groups) -> Result<Column> {
    let counts = counts(values, groups);
    Ok(match values {
        Column::Int(values) => {
            let fit = |(total, count)| match i64::try_from(total) {
                Ok(total) => Ok((count > 0).then_some(total)),
                Err(_) => Err(Error::Overflow),
            };
            let totals = int_totals(values, groups).into_iter().zip(counts);
            Column::Int(totals.map(fit).collect::<Result<_>>()?)
        }
        Column::Float(values) => {
            let totals = float_totals(values, groups).into_iter().zip(counts);
            let fit = |(total, count)| Ok((count > 0).then_some(finite(total)?));
            Column::Float(totals.map(fit).collect::<Result<_>>()?)
        }
        _ => unreachable!("only numbers are added"),
    })
}

fn average(values: &Column, ty: Type, groups: &Groups) -> Result<Column> {
    let counts = counts(values, groups);
    let totals: Vec<f64> = match values {
        Column::Int(values) => {
            let scale = if ty == Type::Dec { 100.0 } else { 1.0 };
            int_totals(values, groups)
                .into_iter()
                .map(|total| total as f64 / scale)
                .collect()
        }
        Column::Float(values) => float_totals(values, groups),
        _ => unreachable!("only numbers are added"),
    };
    let divide = |(total, count)| match count {
        0 => Ok(None),
        count => finite(total / count as f64).map(Some),
    };
    Ok(Column::Float(
        totals
            .into_iter()
            .zip(counts)
            .map(divide)
            .collect::<Result<_>>()?,
    ))
}

/// The row with the best value of each group, the first of equal ones.
fn best_rows(
    values: &Column,
    groups: &Groups,
    better: fn(&Column, usize, usize) -> bool,
) -> Vec<Option<usize>> {
    let mut best: Vec<Option<usize>> = vec![None; groups.first_rows.len()];
    for (row, (&group, present)) in groups.group_of.iter().zip(values.present()).enumerate() {
        if present && best[group].is_none_or(|best| better(values, row, best)) {
            best[group] = Some(row);
        }
    }
    best
}

/// The first or the last row with a value in each group.
fn end_rows(values: &Column, groups: &Groups, first: bool) -> Vec<Option<usize>> {
    let mut rows = vec![None; groups.first_rows.len()];
    for (row, (&group, present)) in groups.group_of.iter().zip(values.present()).enumerate() {
        if present && !(first && rows[group].is_some()) {
            rows[group] = Some(row);
        }
    }
    rows
}

/// Whether the value of row `a` is smaller than that of row `b`.
fn is_less(values: &Column, a: usize, b: usize) -> bool {
    match values {
        Column::Int(v) => v[a] < v[b],
        Column::Bool(v) => v[a] < v[b],
        Column::Str(v) => v[a] < v[b],
        Column::Float(v) => v[a] < v[b],
        Column::Unread => unreachable!("the plan reads every column that a stage uses"),
    }
}
