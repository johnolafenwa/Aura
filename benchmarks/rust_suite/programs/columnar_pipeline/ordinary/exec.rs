//! Runs the steps of a plan over whole tables.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::aggregate::aggregate;
use crate::ast::JoinKind;
use crate::error::Result;
use crate::expr::{Expr, Rows};
use crate::groups::Groups;
use crate::plan::{Join, Key, Plan, Step, TableRef};
use crate::storage::StoredTable;
use crate::value::{Column, Table};
use crate::window::{window_column, Frame};

/// What pipelines have read from opened tables since the program started.
#[derive(Debug, Default)]
pub struct Counters {
    pub groups_read: u64,
    pub groups_skipped: u64,
    pub chunks_read: u64,
}

/// The columns between two steps. The plan knows their names and types.
pub struct Batch {
    pub columns: Vec<Rc<Column>>,
    pub rows: usize,
}

impl Batch {
    fn take(&self, rows: &[usize]) -> Batch {
        let columns = self
            .columns
            .iter()
            .map(|column| Rc::new(column.take(rows)))
            .collect();
        Batch {
            columns,
            rows: rows.len(),
        }
    }

    fn set_column(&mut self, index: usize, column: Rc<Column>) {
        if index == self.columns.len() {
            self.columns.push(column);
        } else {
            self.columns[index] = column;
        }
    }

    pub fn evaluate(&self, expr: &Expr) -> Result<Rc<Column>> {
        expr.eval(&self.columns, Rows::All(self.rows))
    }

    /// The rows in the order of the keys. Every sort is stable, so sorting by
    /// the last key first leaves the rows ordered by the first.
    pub fn sorted(&self, keys: &[Key]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.rows).collect();
        for key in keys.iter().rev() {
            sort_rows(&mut order, &self.columns[key.column], key.descending);
        }
        order
    }
}

/// Sorts rows by one column. A null comes before every value.
fn sort_rows(order: &mut [usize], column: &Column, descending: bool) {
    fn sort<T>(
        order: &mut [usize],
        values: &[Option<T>],
        descending: bool,
        compare: impl Fn(&Option<T>, &Option<T>) -> Ordering,
    ) {
        if descending {
            order.sort_by(|&a, &b| compare(&values[b], &values[a]));
        } else {
            order.sort_by(|&a, &b| compare(&values[a], &values[b]));
        }
    }
    match column {
        Column::Int(v) => sort(order, v, descending, Ord::cmp),
        Column::Bool(v) => sort(order, v, descending, Ord::cmp),
        Column::Str(v) => sort(order, v, descending, Ord::cmp),
        Column::Float(v) => {
            sort(order, v, descending, |a, b| {
                a.partial_cmp(b).unwrap_or(Ordering::Equal)
            });
        }
        Column::Unread => unreachable!("the plan reads every column that a stage uses"),
    }
}

pub fn run(plan: Plan, counters: &mut Counters) -> Result<Table> {
    let mut batch = match &plan.source {
        TableRef::Memory(table) => memory_batch(table),
        TableRef::Stored(table) => {
            let mut kept = Vec::with_capacity(table.groups.len());
            for group in &table.groups {
                if plan.pruners.iter().any(|pruner| pruner.rules_out(group)) {
                    counters.groups_skipped += 1;
                } else {
                    counters.groups_read += 1;
                    kept.push(group);
                }
            }
            let rows = kept.iter().map(|group| group.rows).sum();
            let columns = table.read(kept, &plan.needed, || counters.chunks_read += 1)?;
            Batch {
                columns: columns.into_iter().map(Rc::new).collect(),
                rows,
            }
        }
    };
    for step in &plan.steps {
        batch = run_step(step, batch, counters)?;
    }
    Ok(Table {
        schema: plan.schema,
        columns: batch.columns,
        rows: batch.rows,
    })
}

fn memory_batch(table: &Table) -> Batch {
    Batch {
        columns: table.columns.clone(),
        rows: table.rows,
    }
}

/// The whole table of a `join` or a `union`.
fn load(table: &TableRef, counters: &mut Counters) -> Result<Batch> {
    match table {
        TableRef::Memory(table) => Ok(memory_batch(table)),
        TableRef::Stored(table) => {
            counters.groups_read += table.groups.len() as u64;
            counters.chunks_read += (table.groups.len() * table.schema.len()) as u64;
            stored_batch(table)
        }
    }
}

pub fn stored_batch(table: &StoredTable) -> Result<Batch> {
    let columns = table.read_all()?.into_iter().map(Rc::new).collect();
    Ok(Batch {
        columns,
        rows: table.rows(),
    })
}

fn run_step(step: &Step, mut batch: Batch, counters: &mut Counters) -> Result<Batch> {
    match step {
        Step::Filter(condition) => {
            let passes = batch.evaluate(condition)?;
            let rows = passes.bools().iter().enumerate();
            let kept: Vec<usize> = rows
                .filter(|(_, passes)| **passes == Some(true))
                .map(|(row, _)| row)
                .collect();
            Ok(if kept.len() == batch.rows {
                batch
            } else {
                batch.take(&kept)
            })
        }
        Step::Select(exprs) => {
            let columns = exprs
                .iter()
                .map(|expr| batch.evaluate(expr))
                .collect::<Result<_>>()?;
            Ok(Batch {
                columns,
                rows: batch.rows,
            })
        }
        Step::Derive(items) => {
            for (index, expr) in items {
                let column = batch.evaluate(expr)?;
                batch.set_column(*index, column);
            }
            Ok(batch)
        }
        Step::Join(join) => {
            let right = load(&join.right, counters)?;
            Ok(run_join(join, &batch, &right))
        }
        Step::Group { keys, aggregates } => {
            let groups = Groups::of_rows(&batch.columns, keys, batch.rows);
            let keys = keys
                .iter()
                .map(|&key| Ok(batch.columns[key].take(&groups.first_rows)));
            let values = aggregates
                .iter()
                .map(|item| aggregate(item, &batch, &groups));
            let columns = keys.chain(values).map(|column| column.map(Rc::new));
            Ok(Batch {
                columns: columns.collect::<Result<_>>()?,
                rows: groups.first_rows.len(),
            })
        }
        Step::Sort(keys) => Ok(batch.take(&batch.sorted(keys))),
        Step::Limit { count, offset } => {
            let start = (*offset).min(batch.rows);
            let end = start.saturating_add(*count).min(batch.rows);
            Ok(batch.take(&(start..end).collect::<Vec<_>>()))
        }
        Step::Distinct(keys) => {
            let groups = Groups::of_rows(&batch.columns, keys, batch.rows);
            Ok(batch.take(&groups.first_rows))
        }
        Step::Window { by, order, derive } => {
            let frame = Frame::new(&batch, by, order);
            // Every function sees the columns before the stage.
            let columns = derive
                .iter()
                .map(|(_, function)| window_column(function, &batch, &frame))
                .collect::<Result<Vec<_>>>()?;
            for ((index, _), column) in derive.iter().zip(columns) {
                batch.set_column(*index, Rc::new(column));
            }
            Ok(batch)
        }
        Step::Union(table) => {
            let other = load(table, counters)?;
            for (column, added) in batch.columns.iter_mut().zip(&other.columns) {
                Rc::make_mut(column).extend(added);
            }
            batch.rows += other.rows;
            Ok(batch)
        }
    }
}

fn run_join(join: &Join, left: &Batch, right: &Batch) -> Batch {
    // The keys of both tables are numbered as one column, left rows first.
    let both_keys = |(&left_key, &right_key): (&usize, &usize)| {
        let mut both = (*left.columns[left_key]).clone();
        both.extend(&right.columns[right_key]);
        Groups::of_column(&both)
    };
    let keys = join.left_keys.iter().zip(&join.right_keys);
    let groups = keys
        .map(both_keys)
        .reduce(|groups, more| groups.combined(&more));
    let groups = groups.expect("a join has at least one pair of keys");
    let (left_groups, right_groups) = groups.group_of.split_at(left.rows);

    // The right rows of each group, one group after the other. A row with a
    // null key matches nothing.
    let usable = without_nulls(right, &join.right_keys);
    let mut starts = vec![0; groups.first_rows.len() + 1];
    for (&group, _) in right_groups
        .iter()
        .zip(&usable)
        .filter(|(_, usable)| **usable)
    {
        starts[group + 1] += 1;
    }
    for group in 1..starts.len() {
        starts[group] += starts[group - 1];
    }
    let mut next = starts.clone();
    let mut rows = vec![0; starts[starts.len() - 1]];
    for (row, &group) in right_groups.iter().enumerate() {
        if usable[row] {
            rows[next[group]] = row;
            next[group] += 1;
        }
    }

    let usable = without_nulls(left, &join.left_keys);
    let mut left_rows = Vec::with_capacity(left.rows);
    let mut right_rows = Vec::with_capacity(left.rows);
    for (row, &group) in left_groups.iter().enumerate() {
        let found = if usable[row] {
            &rows[starts[group]..starts[group + 1]]
        } else {
            &[]
        };
        match join.kind {
            JoinKind::Semi | JoinKind::Anti => {
                if found.is_empty() == (join.kind == JoinKind::Anti) {
                    left_rows.push(row);
                }
            }
            JoinKind::Left if found.is_empty() => {
                left_rows.push(row);
                right_rows.push(None);
            }
            JoinKind::Inner | JoinKind::Left => {
                left_rows.extend(found.iter().map(|_| row));
                right_rows.extend(found.iter().copied().map(Some));
            }
        }
    }

    let mut result = left.take(&left_rows);
    for &column in &join.right_columns {
        result
            .columns
            .push(Rc::new(right.columns[column].take_or_null(&right_rows)));
    }
    result
}

/// Whether each row has a value in every key.
fn without_nulls(batch: &Batch, keys: &[usize]) -> Vec<bool> {
    let mut usable = vec![true; batch.rows];
    for &key in keys {
        for (usable, present) in usable.iter_mut().zip(batch.columns[key].present()) {
            *usable &= present;
        }
    }
    usable
}
