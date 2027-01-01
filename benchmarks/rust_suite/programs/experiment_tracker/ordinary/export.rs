//! Writes the runs of a project as a table or as JSON.

use crate::compare::names_of;
use crate::error::Result;
use crate::json::quoted;
use crate::number::units_text;
use crate::points::NAN;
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
    let mut out = format!("{{\"project\":{},\"runs\":[\n", quoted(project));
    for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            out += ",\n";
        }
        let place = run.parent.and_then(|id| places.get(&id));
        out += &format!(
            "{{\"name\":{},\"state\":\"{}\",\"parent\":{},\"created\":{},\"ended\":{},\"params\":",
            quoted(&run.name),
            run.state.name(),
            or_null(place),
            run.created,
            or_null(run.ended.as_ref())
        );
        object(&mut out, run.params.iter(), |out, value| match value {
            Literal::Text(text) => *out += &quoted(text),
            other => *out += &other.plain_text(),
        });
        out += ",\"tags\":";
        object(&mut out, run.tags.iter(), |out, text| *out += &quoted(text));
        out += ",\"metrics\":";
        let mut metrics = Vec::new();
        for (name, series) in &run.metrics {
            metrics.push((name, store.points(series)?));
        }
        object(&mut out, metrics.into_iter(), |out, points| {
            out.push('[');
            for (i, (step, value)) in points.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if value == NAN {
                    *out += &format!("[{step},null]");
                } else {
                    *out += &format!("[{step},{}]", units_text(value));
                }
            }
            out.push(']');
        });
        out.push('}');
    }
    if !runs.is_empty() {
        out.push('\n');
    }
    out += "]}\n";
    Ok(out)
}

fn or_null<T: ToString>(value: Option<&T>) -> String {
    value.map_or_else(|| "null".to_string(), T::to_string)
}

/// Writes an object whose values `write` adds.
fn object<'a, T>(
    out: &mut String,
    parts: impl Iterator<Item = (&'a String, T)>,
    write: impl Fn(&mut String, T),
) {
    out.push('{');
    for (i, (name, value)) in parts.enumerate() {
        if i > 0 {
            out.push(',');
        }
        *out += &quoted(name);
        out.push(':');
        write(out, value);
    }
    out.push('}');
}
