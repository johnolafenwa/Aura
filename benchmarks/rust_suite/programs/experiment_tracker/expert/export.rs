//! Writes the runs of a project as a table or as JSON.

use crate::compare::names_of;
use crate::error::Result;
use crate::json::push_quoted;
use crate::number::{push_units, push_whole, units_text};
use crate::points::{Points, NAN};
use crate::store::Store;
use crate::table::Table;
use crate::tracker::Run;
use crate::value::Literal;
use std::collections::HashMap;

/// The table of `export`, with at most `limit` rows.
pub fn runs_table(runs: &[&Run], limit: usize) -> Table {
    let params = names_of(runs, |run| &run.params);
    let tags = names_of(runs, |run| &run.tags);
    let metrics = names_of(runs, |run| &run.metrics);
    let fixed = ["id", "name", "state", "parent", "created", "ended"].map(String::from);
    let names = fixed
        .into_iter()
        .chain(params.iter().map(|name| format!("param.{name}")))
        .chain(tags.iter().map(|name| format!("tag.{name}")))
        .chain(metrics.iter().map(|name| format!("metric.{name}")));
    let mut table = Table::new(names);
    for run in runs.iter().take(limit) {
        let mut row = vec![
            Some(run.id.to_string()),
            Some(run.name.clone()),
            Some(run.state.name().to_string()),
            run.parent.map(|id| id.to_string()),
            Some(run.created.to_string()),
            run.ended.map(|time| time.to_string()),
        ];
        row.extend(
            params
                .iter()
                .map(|name| run.params.get(*name).map(Literal::plain_text)),
        );
        row.extend(tags.iter().map(|name| run.tags.get(*name).cloned()));
        row.extend(metrics.iter().map(|name| {
            let values = run.metrics.get(*name)?.summary.values?;
            Some(units_text(values.last))
        }));
        table.rows.push(row);
    }
    table
}

pub fn json(store: &Store, project: &str, runs: &[&Run]) -> Result<String> {
    let places: HashMap<u64, usize> = runs
        .iter()
        .enumerate()
        .map(|(i, run)| (run.id, i))
        .collect();
    let mut out = String::from("{\"project\":");
    push_quoted(&mut out, project);
    out.push_str(",\"runs\":[\n");
    for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        out.push_str("{\"name\":");
        push_quoted(&mut out, &run.name);
        out.push_str(",\"state\":\"");
        out.push_str(run.state.name());
        out.push_str("\",\"parent\":");
        let place = run.parent.and_then(|id| places.get(&id));
        push_or_null(&mut out, place.map(|place| *place as u64));
        out.push_str(",\"created\":");
        push_whole(&mut out, run.created);
        out.push_str(",\"ended\":");
        push_or_null(&mut out, run.ended);
        out.push_str(",\"params\":{");
        for (i, (name, value)) in run.params.iter().enumerate() {
            push_key(&mut out, name, i);
            match value {
                Literal::Text(text) => push_quoted(&mut out, text),
                Literal::Number(units) => push_units(&mut out, *units),
                Literal::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            }
        }
        out.push_str("},\"tags\":{");
        for (i, (name, text)) in run.tags.iter().enumerate() {
            push_key(&mut out, name, i);
            push_quoted(&mut out, text);
        }
        out.push_str("},\"metrics\":{");
        for (i, (name, series)) in run.metrics.iter().enumerate() {
            push_key(&mut out, name, i);
            let points = store.points(series)?;
            push_points(&mut out, &points);
        }
        out.push_str("}}");
    }
    if !runs.is_empty() {
        out.push('\n');
    }
    out.push_str("]}\n");
    Ok(out)
}

/// Adds the name of a value in an object.
fn push_key(out: &mut String, name: &str, position: usize) {
    if position > 0 {
        out.push(',');
    }
    push_quoted(out, name);
    out.push(':');
}

fn push_points(out: &mut String, points: &Points) {
    out.reserve(points.len() * 16);
    out.push('[');
    for (i, (step, value)) in points.iter().enumerate() {
        out.push_str(if i > 0 { ",[" } else { "[" });
        push_whole(out, step);
        out.push(',');
        if value == NAN {
            out.push_str("null");
        } else {
            push_units(out, value);
        }
        out.push(']');
    }
    out.push(']');
}

fn push_or_null(out: &mut String, value: Option<u64>) {
    match value {
        Some(value) => push_whole(out, value),
        None => out.push_str("null"),
    }
}
