//! Turns a parsed pipeline into bound steps. Every error about names and
//! types is found here, before any row is read.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{JoinKind, Named, Pipeline, SortKey, Stage};
use crate::bind::{
    bind, bind_aggregate, bind_condition, bind_window, column_index, Aggregate, WindowFunction,
};
use crate::error::{Error, Result};
use crate::expr::Expr;
use crate::prune::{needed_columns, pruners, Pruner};
use crate::storage::StoredTable;
use crate::value::{Field, Schema, Table};

/// A table that a script has defined.
#[derive(Clone)]
pub enum TableRef {
    Memory(Rc<Table>),
    Stored(Rc<StoredTable>),
}

impl TableRef {
    pub fn schema(&self) -> &Schema {
        match self {
            TableRef::Memory(table) => &table.schema,
            TableRef::Stored(table) => &table.schema,
        }
    }
}

pub type Tables = HashMap<String, TableRef>;

pub fn find_table<'a>(tables: &'a Tables, name: &str) -> Result<&'a TableRef> {
    tables.get(name).ok_or(Error::NoSuchTable)
}

pub struct Plan {
    pub source: TableRef,
    /// The columns to read when the source is a stored table.
    pub needed: Vec<bool>,
    pub pruners: Vec<Pruner>,
    pub steps: Vec<Step>,
    pub schema: Schema,
}

pub enum Step {
    Filter(Expr),
    Select(Vec<Expr>),
    /// Each value goes to a column index, which may be one past the last.
    Derive(Vec<(usize, Expr)>),
    Join(Join),
    /// Without `keys` this is `agg`, which gives one row even for no rows.
    Group {
        keys: Vec<usize>,
        aggregates: Vec<Aggregate>,
    },
    /// Without a limit this keeps all rows.
    Sort {
        keys: Vec<Key>,
        limit: Option<usize>,
    },
    Limit {
        count: usize,
        offset: usize,
    },
    Distinct(Vec<usize>),
    Window {
        by: Vec<usize>,
        order: Vec<Key>,
        derive: Vec<(usize, WindowFunction)>,
    },
    Union(TableRef),
}

pub struct Join {
    pub kind: JoinKind,
    pub right: TableRef,
    pub left_keys: Vec<usize>,
    pub right_keys: Vec<usize>,
    /// The right columns that the result keeps.
    pub right_columns: Vec<usize>,
}

pub struct Key {
    pub column: usize,
    pub descending: bool,
}

pub fn plan(pipeline: &Pipeline, tables: &Tables) -> Result<Plan> {
    let source = find_table(tables, &pipeline.source)?.clone();
    let mut schema = source.schema().clone();
    let steps = pipeline
        .stages
        .iter()
        .map(|stage| plan_stage(stage, &mut schema, tables));
    let mut steps = steps.collect::<Result<Vec<_>>>()?;
    // A sort only has to order the rows that a limit after it keeps.
    for index in 1..steps.len() {
        if let [Step::Sort { limit, .. }, Step::Limit { count, offset }] =
            &mut steps[index - 1..=index]
        {
            *limit = Some(count.saturating_add(*offset));
        }
    }
    Ok(Plan {
        needed: needed_columns(source.schema(), &pipeline.stages),
        pruners: pruners(source.schema(), &pipeline.stages),
        source,
        steps,
        schema,
    })
}

/// Binds one stage and changes `schema` to that of its result.
fn plan_stage(stage: &Stage, schema: &mut Schema, tables: &Tables) -> Result<Step> {
    match stage {
        Stage::Where(condition) => Ok(Step::Filter(bind_condition(condition, schema)?)),
        Stage::Select(items) => {
            let mut result = Schema::new();
            let mut exprs = Vec::with_capacity(items.len());
            for Named { name, expr } in items {
                let expr = bind(expr, schema)?;
                add_field(&mut result, name, &expr)?;
                exprs.push(expr);
            }
            *schema = result;
            Ok(Step::Select(exprs))
        }
        Stage::Derive(items) => {
            let mut derived = Vec::with_capacity(items.len());
            for Named { name, expr } in items {
                let expr = bind(expr, schema)?;
                derived.push((set_field(schema, name, expr.ty), expr));
            }
            Ok(Step::Derive(derived))
        }
        Stage::Join { kind, table, on } => plan_join(*kind, table, on, schema, tables),
        Stage::Group { keys, aggregates } => plan_group(keys, aggregates, schema),
        Stage::Agg(aggregates) => plan_group(&[], aggregates, schema),
        Stage::Sort(keys) => Ok(Step::Sort {
            keys: sort_keys(keys, schema)?,
            limit: None,
        }),
        Stage::Limit { count, offset } => {
            // More rows than memory can hold are all of them.
            let size = |n: i64| usize::try_from(n).unwrap_or(usize::MAX);
            Ok(Step::Limit {
                count: size(*count),
                offset: size(*offset),
            })
        }
        Stage::Distinct(names) if names.is_empty() => {
            Ok(Step::Distinct((0..schema.len()).collect()))
        }
        Stage::Distinct(names) => Ok(Step::Distinct(column_indexes(names, schema)?)),
        Stage::Window { by, order, derive } => {
            let by = column_indexes(by, schema)?;
            let order = sort_keys(order, schema)?;
            let input = schema.clone();
            let mut derived = Vec::with_capacity(derive.len());
            for Named { name, expr } in derive {
                let function = bind_window(expr, &input)?;
                derived.push((set_field(schema, name, function.ty()), function));
            }
            Ok(Step::Window {
                by,
                order,
                derive: derived,
            })
        }
        Stage::Union(name) => {
            let table = find_table(tables, name)?;
            if table.schema() != schema {
                return Err(Error::Type);
            }
            Ok(Step::Union(table.clone()))
        }
    }
}

fn plan_join(
    kind: JoinKind,
    table: &str,
    on: &[(String, String)],
    schema: &mut Schema,
    tables: &Tables,
) -> Result<Step> {
    let right = find_table(tables, table)?.clone();
    let right_schema = right.schema();
    let mut left_keys = Vec::with_capacity(on.len());
    let mut right_keys = Vec::with_capacity(on.len());
    for (left_name, right_name) in on {
        let left_key = column_index(schema, left_name)?;
        let right_key = column_index(right_schema, right_name)?;
        if schema[left_key].ty != right_schema[right_key].ty {
            return Err(Error::Type);
        }
        left_keys.push(left_key);
        right_keys.push(right_key);
    }

    let mut right_columns = Vec::new();
    if matches!(kind, JoinKind::Inner | JoinKind::Left) {
        for (index, field) in right_schema.iter().enumerate() {
            if right_keys.contains(&index) {
                continue;
            }
            let mut name = field.name.clone();
            if has_field(schema, &name) {
                name.push_str("_right");
                if has_field(schema, &name) {
                    return Err(Error::Duplicate);
                }
            }
            schema.push(Field { name, ty: field.ty });
            right_columns.push(index);
        }
    }
    Ok(Step::Join(Join {
        kind,
        right,
        left_keys,
        right_keys,
        right_columns,
    }))
}

fn plan_group(keys: &[String], aggregates: &[Named], schema: &mut Schema) -> Result<Step> {
    let keys = column_indexes(keys, schema)?;
    let mut result = Schema::new();
    for &key in &keys {
        let field = schema[key].clone();
        if has_field(&result, &field.name) {
            return Err(Error::Duplicate);
        }
        result.push(field);
    }
    let mut bound = Vec::with_capacity(aggregates.len());
    for Named { name, expr } in aggregates {
        let aggregate = bind_aggregate(expr, schema)?;
        if has_field(&result, name) {
            return Err(Error::Duplicate);
        }
        result.push(Field {
            name: name.clone(),
            ty: aggregate.ty,
        });
        bound.push(aggregate);
    }
    *schema = result;
    Ok(Step::Group {
        keys,
        aggregates: bound,
    })
}

pub fn has_field(schema: &[Field], name: &str) -> bool {
    schema.iter().any(|field| field.name == name)
}

fn add_field(schema: &mut Schema, name: &str, expr: &Expr) -> Result<()> {
    if has_field(schema, name) {
        return Err(Error::Duplicate);
    }
    schema.push(Field {
        name: name.to_string(),
        ty: expr.ty,
    });
    Ok(())
}

/// Adds a column at the end or replaces the one of that name, and gives its
/// index.
fn set_field(schema: &mut Schema, name: &str, ty: crate::value::Type) -> usize {
    if let Some(index) = schema.iter().position(|field| field.name == name) {
        schema[index].ty = ty;
        return index;
    }
    schema.push(Field {
        name: name.to_string(),
        ty,
    });
    schema.len() - 1
}

fn column_indexes(names: &[String], schema: &[Field]) -> Result<Vec<usize>> {
    names
        .iter()
        .map(|name| column_index(schema, name))
        .collect()
}

fn sort_keys(keys: &[SortKey], schema: &[Field]) -> Result<Vec<Key>> {
    let key = |key: &SortKey| {
        Ok(Key {
            column: column_index(schema, &key.name)?,
            descending: key.descending,
        })
    };
    keys.iter().map(key).collect()
}
