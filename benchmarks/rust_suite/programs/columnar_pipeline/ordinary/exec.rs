//! Runs the steps of a plan over whole tables.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::aggregate::aggregate;
use crate::ast::JoinKind;
use crate::error::Result;
use crate::expr::{Expr, ExprKind};
use crate::plan::{Join, Key, Plan, Step, TableRef};
use crate::storage::StoredTable;
use crate::value::{Column, Table, Value};
use crate::window::window_column;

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
        let columns = self.columns.iter().map(|column| Rc::new(column.take(rows))).collect();
        Batch { columns, rows: rows.len() }
    }

    fn set_column(&mut self, index: usize, column: Column) {
        if index == self.columns.len() {
            self.columns.push(Rc::new(column));
        } else {
            self.columns[index] = Rc::new(column);
        }
    }

    pub fn evaluate(&self, expr: &Expr) -> Result<Column> {
        let mut column = Column::with_capacity(expr.ty, self.rows);
        for row in 0..self.rows {
            column.push(expr.eval(&self.columns, row)?);
        }
        Ok(column)
    }

    /// Puts the values of a row's keys into `key`.
    fn read_key(&self, keys: &[usize], row: usize, key: &mut Vec<Value>) {
        key.clear();
        key.extend(keys.iter().map(|&column| self.columns[column].get(row)));
    }

    /// Orders two rows by the keys.
    pub fn compare(&self, keys: &[Key], a: usize, b: usize) -> Ordering {
        keys.iter()
            .map(|key| {
                let ordering = self.columns[key.column].compare(a, b);
                if key.descending { ordering.reverse() } else { ordering }
            })
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// Numbers the combinations of keys in order of first appearance. Gives
    /// the number of each row, and the first row of each number.
    fn number_groups(&self, keys: &[usize]) -> (Vec<usize>, Vec<usize>) {
        let mut numbers: HashMap<Vec<Value>, usize> = HashMap::new();
        let mut first_rows = Vec::new();
        let mut key = Vec::with_capacity(keys.len());
        let mut group_of = Vec::with_capacity(self.rows);
        for row in 0..self.rows {
            self.read_key(keys, row, &mut key);
            let number = match numbers.get(&key) {
                Some(&number) => number,
                None => {
                    numbers.insert(key.clone(), first_rows.len());
                    first_rows.push(row);
                    first_rows.len() - 1
                }
            };
            group_of.push(number);
        }
        (group_of, first_rows)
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
            Batch { columns: columns.into_iter().map(Rc::new).collect(), rows }
        }
    };
    for step in &plan.steps {
        batch = run_step(step, batch, counters)?;
    }
    Ok(Table { schema: plan.schema, columns: batch.columns, rows: batch.rows })
}

fn memory_batch(table: &Table) -> Batch {
    Batch { columns: table.columns.clone(), rows: table.rows }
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
    Ok(Batch { columns, rows: table.rows() })
}

fn run_step(step: &Step, mut batch: Batch, counters: &mut Counters) -> Result<Batch> {
    match step {
        Step::Filter(condition) => {
            let mut kept = Vec::new();
            for row in 0..batch.rows {
                if let Value::Bool(true) = condition.eval(&batch.columns, row)? {
                    kept.push(row);
                }
            }
            Ok(if kept.len() == batch.rows { batch } else { batch.take(&kept) })
        }
        Step::Select(exprs) => {
            let column = |expr: &Expr| match expr.kind {
                ExprKind::Column(index) => Ok(batch.columns[index].clone()),
                _ => batch.evaluate(expr).map(Rc::new),
            };
            let columns = exprs.iter().map(column).collect::<Result<_>>()?;
            Ok(Batch { columns, rows: batch.rows })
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
            let (group_of, first_rows) = if keys.is_empty() {
                (vec![0; batch.rows], vec![0])
            } else {
                batch.number_groups(keys)
            };
            let keys = keys.iter().map(|&key| Ok(batch.columns[key].take(&first_rows)));
            let values = aggregates
                .iter()
                .map(|item| aggregate(item, &batch, &group_of, first_rows.len()));
            let columns = keys.chain(values).map(|column| column.map(Rc::new));
            Ok(Batch { columns: columns.collect::<Result<_>>()?, rows: first_rows.len() })
        }
        Step::Sort(keys) => {
            let mut order: Vec<usize> = (0..batch.rows).collect();
            order.sort_by(|&a, &b| batch.compare(keys, a, b));
            Ok(batch.take(&order))
        }
        Step::Limit { count, offset } => {
            let start = (*offset).min(batch.rows);
            let end = start.saturating_add(*count).min(batch.rows);
            Ok(batch.take(&(start..end).collect::<Vec<_>>()))
        }
        Step::Distinct(keys) => {
            let mut seen = HashSet::new();
            let mut key = Vec::with_capacity(keys.len());
            let mut kept = Vec::new();
            for row in 0..batch.rows {
                batch.read_key(keys, row, &mut key);
                if !seen.contains(&key) {
                    seen.insert(key.clone());
                    kept.push(row);
                }
            }
            Ok(batch.take(&kept))
        }
        Step::Window { by, order, derive } => {
            let (group_of, first_rows) = batch.number_groups(by);
            let mut partitions = vec![Vec::new(); first_rows.len()];
            for (row, group) in group_of.into_iter().enumerate() {
                partitions[group].push(row);
            }
            for partition in &mut partitions {
                partition.sort_by(|&a, &b| batch.compare(order, a, b));
            }
            // Every function sees the columns before the stage.
            let columns = derive
                .iter()
                .map(|(_, function)| window_column(function, &batch, &partitions, order))
                .collect::<Result<Vec<_>>>()?;
            for ((index, _), column) in derive.iter().zip(columns) {
                batch.set_column(*index, column);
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
    let mut matches: HashMap<Vec<Value>, Vec<usize>> = HashMap::new();
    for row in 0..right.rows {
        let mut key = Vec::with_capacity(join.right_keys.len());
        right.read_key(&join.right_keys, row, &mut key);
        if !key.iter().any(Value::is_null) {
            matches.entry(key).or_default().push(row);
        }
    }

    // A null key finds nothing, because the map holds none.
    let mut key = Vec::with_capacity(join.left_keys.len());
    let mut find = |row: usize| {
        left.read_key(&join.left_keys, row, &mut key);
        matches.get(&key).map_or(&[][..], Vec::as_slice)
    };
    let mut left_rows = Vec::with_capacity(left.rows);
    let mut right_rows = Vec::with_capacity(left.rows);
    for row in 0..left.rows {
        let found = find(row);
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
        result.columns.push(Rc::new(right.columns[column].take_or_null(&right_rows)));
    }
    result
}

