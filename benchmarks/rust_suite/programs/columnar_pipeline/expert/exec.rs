//! Runs the steps of a plan. Steps that pick or reorder rows change only the
//! row numbers of the columns.

use std::rc::Rc;

use crate::aggregate::aggregate;
use crate::ast::JoinKind;
use crate::error::Result;
use crate::eval::{evaluate, filter};
use crate::keys::{combine_joins, group, join_codes};
use crate::plan::{Join, Plan, Step, TableRef};
use crate::sort::sort_rows;
use crate::value::{Column, Picked, Table, NO_ROW};
use crate::window::window_columns;

/// What pipelines have read from opened tables since the program started.
#[derive(Debug, Default)]
pub struct Counters {
    pub groups_read: u64,
    pub groups_skipped: u64,
    pub chunks_read: u64,
}

/// The columns between two steps. The plan knows their names and types.
struct Batch {
    columns: Vec<Column>,
    rows: usize,
}

/// Picks rows from columns. Columns that share row numbers go on sharing.
pub fn pick(columns: &[Column], rows: &Rc<Picked>) -> Vec<Column> {
    let mut composed: Vec<(*const Picked, Rc<Picked>)> = Vec::new();
    let mut pick_one = |column: &Column| {
        let Some(inner) = &column.picked else {
            return Column {
                block: column.block.clone(),
                picked: Some(rows.clone()),
            };
        };
        let known = composed.iter().find(|(from, _)| *from == Rc::as_ptr(inner));
        let picked = known.map(|(_, picked)| picked.clone()).unwrap_or_else(|| {
            let numbers = if rows.has_missing {
                let number = |row: &u32| inner.rows.get(*row as usize).copied().unwrap_or(NO_ROW);
                rows.rows.iter().map(number).collect()
            } else {
                rows.rows
                    .iter()
                    .map(|row| inner.rows[*row as usize])
                    .collect()
            };
            let has_missing = inner.has_missing || rows.has_missing;
            let picked = Rc::new(Picked {
                rows: numbers,
                has_missing,
            });
            composed.push((Rc::as_ptr(inner), picked.clone()));
            picked
        });
        Column {
            block: column.block.clone(),
            picked: Some(picked),
        }
    };
    columns
        .iter()
        .map(|column| {
            if column.is_unread() {
                column.clone()
            } else {
                pick_one(column)
            }
        })
        .collect()
}

impl Batch {
    fn pick(&self, rows: Vec<u32>) -> Batch {
        let rows = Picked::new(rows);
        Batch {
            columns: pick(&self.columns, &rows),
            rows: rows.rows.len(),
        }
    }

    fn set_column(&mut self, index: usize, column: Column) {
        if index == self.columns.len() {
            self.columns.push(column);
        } else {
            self.columns[index] = column;
        }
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
            let columns = table.read(&kept, &plan.needed, || counters.chunks_read += 1)?;
            Batch { columns, rows }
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

/// The whole table of a `join` or a `union`. Only the columns that are `wanted`
/// have values, but all are read.
fn load(table: &TableRef, wanted: &[bool], counters: &mut Counters) -> Result<Batch> {
    match table {
        TableRef::Memory(table) => Ok(memory_batch(table)),
        TableRef::Stored(table) => {
            counters.groups_read += table.groups.len() as u64;
            counters.chunks_read += (table.groups.len() * table.schema.len()) as u64;
            Ok(Batch {
                columns: table.read_all_but_decode(wanted)?,
                rows: table.rows(),
            })
        }
    }
}

fn run_step(step: &Step, mut batch: Batch, counters: &mut Counters) -> Result<Batch> {
    match step {
        Step::Filter(condition) => {
            let kept = filter(condition, &batch.columns, batch.rows)?;
            Ok(if kept.len() == batch.rows {
                batch
            } else {
                batch.pick(kept)
            })
        }
        Step::Select(exprs) => {
            let columns = exprs
                .iter()
                .map(|expr| evaluate(expr, &batch.columns, batch.rows));
            Ok(Batch {
                columns: columns.collect::<Result<_>>()?,
                rows: batch.rows,
            })
        }
        Step::Derive(items) => {
            for (index, expr) in items {
                let column = evaluate(expr, &batch.columns, batch.rows)?;
                batch.set_column(*index, column);
            }
            Ok(batch)
        }
        Step::Join(join) => {
            let is_wanted =
                |column| join.right_keys.contains(&column) || join.right_columns.contains(&column);
            let wanted: Vec<bool> = (0..join.right.schema().len()).map(is_wanted).collect();
            let right = load(&join.right, &wanted, counters)?;
            Ok(run_join(join, &batch, &right))
        }
        Step::Group { keys, aggregates } => {
            let groups = group(keys.iter().map(|&key| &batch.columns[key]), batch.rows);
            let count = if keys.is_empty() {
                1
            } else {
                groups.first_rows.len()
            };
            let keys: Vec<Column> = keys.iter().map(|&key| batch.columns[key].clone()).collect();
            let mut columns = pick(&keys, &Picked::new(groups.first_rows));
            for item in aggregates {
                columns.push(aggregate(item, &batch.columns, &groups.of, count)?);
            }
            Ok(Batch {
                columns,
                rows: count,
            })
        }
        Step::Sort { keys, limit } => {
            Ok(batch.pick(sort_rows(&batch.columns, batch.rows, None, keys, *limit)))
        }
        Step::Limit { count, offset } => {
            let start = (*offset).min(batch.rows);
            let end = start.saturating_add(*count).min(batch.rows);
            Ok(batch.pick((start as u32..end as u32).collect()))
        }
        Step::Distinct(keys) => {
            let groups = group(keys.iter().map(|&key| &batch.columns[key]), batch.rows);
            Ok(batch.pick(groups.first_rows))
        }
        Step::Window { by, order, derive } => {
            let groups = group(by.iter().map(|&key| &batch.columns[key]), batch.rows);
            let columns = window_columns(derive, &batch.columns, &groups, order)?;
            for ((index, _), column) in derive.iter().zip(columns) {
                batch.set_column(*index, column);
            }
            Ok(batch)
        }
        Step::Union(table) => {
            let other = load(table, &vec![true; batch.columns.len()], counters)?;
            let pairs = batch.columns.iter().zip(&other.columns);
            let columns = pairs
                .map(|(a, b)| append(a, batch.rows, b, other.rows))
                .collect();
            Ok(Batch {
                columns,
                rows: batch.rows + other.rows,
            })
        }
    }
}

/// The rows of one column and then those of another.
fn append(first: &Column, first_rows: usize, second: &Column, second_rows: usize) -> Column {
    let parts = [(first, first_rows), (second, second_rows)];
    let vectors = parts.map(|(column, rows)| (crate::keys::whole(column, rows), rows));
    let mut builder =
        crate::value::ColumnBuilder::new(&vectors[0].0.values, first_rows + second_rows);
    for (vector, rows) in &vectors {
        builder.push(vector, *rows);
    }
    let owners = parts
        .iter()
        .flat_map(|(column, _)| column.owners().iter().cloned())
        .collect();
    // SAFETY: the texts come from the two columns.
    unsafe { builder.finish(owners) }
}

fn run_join(join: &Join, left: &Batch, right: &Batch) -> Batch {
    let mut codes = None;
    for (&left_key, &right_key) in join.left_keys.iter().zip(&join.right_keys) {
        let next = join_codes(
            &left.columns[left_key],
            left.rows,
            &right.columns[right_key],
            right.rows,
        );
        codes = Some(match codes {
            None => next,
            Some(codes) => combine_joins(codes, &next),
        });
    }
    let codes = codes.expect("a join has at least one pair of keys");

    // The right rows of code `c` are `matches[starts[c]..starts[c + 1]]`.
    let mut starts = vec![0u32; codes.count + 2];
    for &code in codes.right.iter().filter(|code| **code != NO_ROW) {
        starts[code as usize + 2] += 1;
    }
    let is_unique = starts.iter().all(|count| *count <= 1);

    if let JoinKind::Semi | JoinKind::Anti = join.kind {
        let wanted = join.kind == JoinKind::Semi;
        let found = |code: u32| code != NO_ROW && starts[code as usize + 2] > 0;
        let rows = codes.left.iter().zip(0u32..);
        return left.pick(
            rows.filter(|(code, _)| found(**code) == wanted)
                .map(|(_, row)| row)
                .collect(),
        );
    }

    let keeps_all = join.kind == JoinKind::Left;
    let mut left_rows = Vec::with_capacity(left.rows);
    let mut right_rows = Vec::with_capacity(left.rows);
    let mut has_missing = false;
    if is_unique {
        let mut row_of = vec![NO_ROW; codes.count];
        for (row, &code) in (0u32..).zip(&codes.right) {
            if code != NO_ROW {
                row_of[code as usize] = row;
            }
        }
        for (row, &code) in (0u32..).zip(&codes.left) {
            let found = row_of.get(code as usize).copied().unwrap_or(NO_ROW);
            if found != NO_ROW || keeps_all {
                left_rows.push(row);
                right_rows.push(found);
                has_missing |= found == NO_ROW;
            }
        }
    } else {
        for code in 2..starts.len() {
            starts[code] += starts[code - 1];
        }
        let mut matches = vec![0; starts[codes.count + 1] as usize];
        // Filling the rows of a code moves its start, which is one place too
        // far down before, to the right place.
        for (row, &code) in (0u32..).zip(&codes.right) {
            if code != NO_ROW {
                let next = &mut starts[code as usize + 1];
                matches[*next as usize] = row;
                *next += 1;
            }
        }
        for (row, &code) in (0u32..).zip(&codes.left) {
            let found = if code == NO_ROW {
                &[][..]
            } else {
                &matches[starts[code as usize] as usize..starts[code as usize + 1] as usize]
            };
            if found.is_empty() && keeps_all {
                left_rows.push(row);
                right_rows.push(NO_ROW);
                has_missing = true;
            }
            for &right_row in found {
                left_rows.push(row);
                right_rows.push(right_row);
            }
        }
    }

    // When every row has one match, the left side stays as it is.
    let same_left =
        left_rows.len() == left.rows && (is_unique || left_rows.is_sorted_by(|a, b| a < b));
    let rows = left_rows.len();
    let mut columns = if same_left {
        left.columns.clone()
    } else {
        pick(&left.columns, &Picked::new(left_rows))
    };
    let kept: Vec<Column> = join
        .right_columns
        .iter()
        .map(|&column| right.columns[column].clone())
        .collect();
    columns.extend(pick(
        &kept,
        &Rc::new(Picked {
            rows: right_rows,
            has_missing,
        }),
    ));
    Batch { columns, rows }
}

/// Drops what a table that is kept does not need.
pub fn compact(table: Table) -> Table {
    let rows = table.rows;
    let columns = table
        .columns
        .into_iter()
        .map(|column| column.compact(rows))
        .collect();
    Table { columns, ..table }
}
