//! The `runs` statement: filter, group, select, sort and cut.

use crate::ast::{self, Item, Query};
use crate::error::{Fault, Result};
use crate::expr::{bind, bind_aggregate, bind_filter, Evaluator, Expr};
use crate::store::Store;
use crate::table::Table;
use crate::tracker::Run;
use crate::value::{Key, Value};
use std::cmp::Ordering;
use std::collections::HashMap;

/// What to sort by: a column or an expression of its own.
enum SortKey {
    Column(usize),
    Expr(Expr),
}

pub fn query(store: &Store, query: &Query) -> Result<Table> {
    let project = store.tracker.project(&query.project)?;
    let filter = bind_filter(&query.filter)?;
    let keys = bind_items(&query.group, bind)?;
    bind_items(&query.select, bind_aggregate)?;

    let single = query.select.iter().any(|item| has_aggregate(&item.expr))
        || query.order.iter().any(|sort| has_aggregate(&sort.expr));
    let items = columns(query, single);
    let names: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(i, item)| column_name(item, i))
        .collect();
    let mut order = Vec::new();
    for sort in &query.order {
        let column = match &sort.expr {
            ast::Expr::Plain(name) => names.iter().position(|column| column == name),
            _ => None,
        };
        let key = match column {
            Some(column) => SortKey::Column(column),
            None => SortKey::Expr(bind_aggregate(&sort.expr)?),
        };
        order.push((key, sort.descending));
    }
    if (1..names.len()).any(|i| names[..i].contains(&names[i])) {
        return Err(Fault::Duplicate);
    }
    let columns = bind_items(&items, bind_aggregate)?;

    let evaluator = Evaluator { store };
    let runs = evaluator.filter(project, &filter)?;
    let rows: Vec<Vec<&Run>> = if !keys.is_empty() {
        group(evaluator, &runs, &keys)?
    } else if single {
        vec![runs]
    } else {
        runs.into_iter().map(|run| vec![run]).collect()
    };

    let mut sorted = Vec::with_capacity(rows.len());
    for row in &rows {
        let values = order.iter().map(|(key, _)| match key {
            SortKey::Column(column) => evaluator.group(&columns[*column], row),
            SortKey::Expr(expr) => evaluator.group(expr, row),
        });
        sorted.push((values.collect::<Result<Vec<Value>>>()?, row));
    }
    sorted.sort_by(|a, b| {
        let pairs = a.0.iter().zip(&b.0).zip(&order);
        let mut orders = pairs.map(|((a, b), (_, descending))| a.sort_order(b, *descending));
        orders
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    });

    let mut table = Table::new(names);
    let limit = query.limit.unwrap_or(usize::MAX);
    for (_, row) in sorted.into_iter().skip(query.offset).take(limit) {
        let cells = columns
            .iter()
            .map(|expr| Ok(evaluator.group(expr, row)?.cell()));
        table.rows.push(cells.collect::<Result<_>>()?);
    }
    Ok(table)
}

fn bind_items(items: &[Item], bind: fn(&ast::Expr) -> Result<Expr>) -> Result<Vec<Expr>> {
    items.iter().map(|item| bind(&item.expr)).collect()
}

/// Groups runs by the values of expressions, in order of first appearance.
pub fn group<'a>(
    evaluator: Evaluator,
    runs: &[&'a Run],
    keys: &[Expr],
) -> Result<Vec<Vec<&'a Run>>> {
    let mut groups: Vec<Vec<&Run>> = Vec::new();
    let mut places: HashMap<Vec<Key>, usize> = HashMap::new();
    for run in runs {
        let values = keys
            .iter()
            .map(|key| Ok(evaluator.group(key, &[run])?.key()));
        let place = *places
            .entry(values.collect::<Result<_>>()?)
            .or_insert(groups.len());
        if place == groups.len() {
            groups.push(Vec::new());
        }
        groups[place].push(run);
    }
    Ok(groups)
}

/// The items of `select`, or what stands for them.
fn columns(query: &Query, single: bool) -> Vec<Item> {
    let plain = |name: &str| Item {
        expr: ast::Expr::Plain(name.to_string()),
        name: None,
    };
    let count = || Item {
        expr: ast::Expr::Call("count".to_string(), Vec::new()),
        name: Some("count".to_string()),
    };
    if !query.select.is_empty() {
        query.select.clone()
    } else if !query.group.is_empty() {
        query.group.iter().cloned().chain([count()]).collect()
    } else if single {
        vec![count()]
    } else {
        ["id", "name", "state"].map(plain).to_vec()
    }
}

fn column_name(item: &Item, position: usize) -> String {
    match (&item.name, &item.expr) {
        (Some(name), _) | (None, ast::Expr::Plain(name)) => name.clone(),
        (None, ast::Expr::Param(name)) => format!("param.{name}"),
        (None, ast::Expr::Tag(name)) => format!("tag.{name}"),
        (None, ast::Expr::Metric(metric)) => metric.column(),
        _ => format!("column{}", position + 1),
    }
}

fn has_aggregate(expr: &ast::Expr) -> bool {
    use ast::Expr::*;
    match expr {
        Number(_) | Text(_) | Bool(_) | Plain(_) | Param(_) | Tag(_) | Metric(_) => false,
        Call(name, arguments) => {
            matches!(
                name.as_str(),
                "count" | "sum" | "mean" | "min" | "max" | "median" | "std"
            ) || arguments.iter().any(has_aggregate)
        }
        Negate(a) | Not(a) | Matches(a, _) | In(a, _) | IsMissing(a) => has_aggregate(a),
        And(a, b) | Or(a, b) | Compare(_, a, b) | Calculate(_, a, b) => {
            has_aggregate(a) || has_aggregate(b)
        }
    }
}
