//! Tables that set runs side by side, and how much parameters say about a metric.

use crate::ast::Metric;
use crate::error::{Fault, Result};
use crate::expr::Evaluator;
use crate::number::{millionths, real_text};
use crate::statistics::Statistic;
use crate::store::Store;
use crate::table::Table;
use crate::tracker::Run;
use crate::value::Literal;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The names that one of the runs has, in ascending order.
pub fn names_of<'a, T: 'a>(
    runs: &[&'a Run],
    part: impl Fn(&'a Run) -> &'a BTreeMap<String, T>,
) -> Vec<&'a str> {
    let names: BTreeSet<&str> = runs
        .iter()
        .flat_map(|run| part(run).keys())
        .map(String::as_str)
        .collect();
    names.into_iter().collect()
}

fn all_different<T: Eq + std::hash::Hash>(items: &[T]) -> bool {
    let mut seen = HashSet::new();
    items.iter().all(|item| seen.insert(item))
}

/// Adds a row unless all its values are equal.
fn push_different<T: PartialEq>(
    table: &mut Table,
    field: String,
    values: Vec<Option<T>>,
    text: impl Fn(&T) -> String,
) {
    if values.iter().any(|value| *value != values[0]) {
        let cells = values.iter().map(|value| value.as_ref().map(&text));
        table
            .rows
            .push([Some(field)].into_iter().chain(cells).collect());
    }
}

pub fn compare(store: &Store, ids: &[u64], metrics: &Option<Vec<String>>) -> Result<Table> {
    let runs: Vec<&Run> = ids
        .iter()
        .map(|id| store.tracker.run(*id))
        .collect::<Result<_>>()?;
    let known = names_of(&runs, |run| &run.metrics);
    let shown = match metrics {
        Some(metrics) => metrics.iter().map(String::as_str).collect(),
        None => known.clone(),
    };
    if shown.iter().any(|name| known.binary_search(name).is_err()) {
        return Err(Fault::NoMetric);
    }
    if !all_different(ids) || !all_different(&shown) {
        return Err(Fault::Duplicate);
    }

    let names = ids.iter().map(|id| format!("run {id}"));
    let mut table = Table::new(["field".to_string()].into_iter().chain(names));
    let of = |value: fn(&Run) -> Option<String>| runs.iter().map(|run| value(run)).collect();
    push_different(
        &mut table,
        "name".into(),
        of(|run| Some(run.name.clone())),
        String::clone,
    );
    push_different(
        &mut table,
        "state".into(),
        of(|run| Some(run.state.name().into())),
        String::clone,
    );
    let duration = |run: &Run| run.ended.map(|time| (time - run.created).to_string());
    push_different(&mut table, "duration".into(), of(duration), String::clone);
    for name in names_of(&runs, |run| &run.params) {
        let values = runs.iter().map(|run| run.params.get(name)).collect();
        push_different(&mut table, format!("param.{name}"), values, |value| {
            value.plain_text()
        });
    }
    for name in names_of(&runs, |run| &run.tags) {
        let values = runs.iter().map(|run| run.tags.get(name)).collect();
        push_different(&mut table, format!("tag.{name}"), values, |text| {
            text.to_string()
        });
    }
    for name in shown {
        for (statistic, ending) in [
            (Statistic::Last, ""),
            (Statistic::Min, ".min"),
            (Statistic::Max, ".max"),
        ] {
            let mut row = vec![Some(format!("metric.{name}{ending}"))];
            for run in &runs {
                let value = Evaluator { store }.statistic(run, name, statistic)?;
                row.push(value.map(real_text));
            }
            table.rows.push(row);
        }
    }
    Ok(table)
}

/// How much a parameter says about the target.
struct Score<'a> {
    param: &'a str,
    runs: usize,
    values: usize,
    score: f64,
    /// Only for numbers.
    correlation: Option<f64>,
}

/// Twice the rank of each value minus the number of values and one.
fn ranks<T: PartialOrd + Copy>(values: &[T]) -> Vec<i64> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| {
        values[*a]
            .partial_cmp(&values[*b])
            .expect("values have an order")
    });
    let mut ranks = vec![0; values.len()];
    let mut before = 0;
    for equal in order.chunk_by(|a, b| values[*a] == values[*b]) {
        // Twice the number of smaller ones, plus the number of equal ones, plus 1.
        let twice = 2 * before + equal.len() + 1;
        for position in equal {
            ranks[*position] = twice as i64 - (values.len() as i64 + 1);
        }
        before += equal.len();
    }
    ranks
}

fn product_sum(a: &[i64], b: &[i64]) -> f64 {
    let sum: i128 = a.iter().zip(b).map(|(a, b)| i128::from(a * b)).sum();
    sum as f64
}

fn score<'a>(param: &'a str, runs: &[(&'a Run, f64)]) -> Option<Score<'a>> {
    let some = runs
        .iter()
        .filter_map(|(run, target)| Some((run.params.get(param)?, *target)));
    let (values, targets): (Vec<&Literal>, Vec<f64>) = some.unzip();
    let y = ranks(&targets);
    let syy = product_sum(&y, &y);
    // The sum of the ranks and the number of runs for each value.
    let mut groups: BTreeMap<&Literal, (i64, u64)> = BTreeMap::new();
    for (value, rank) in values.iter().zip(&y) {
        let group = groups.entry(value).or_default();
        group.0 += rank;
        group.1 += 1;
    }
    if groups.len() < 2 {
        return None;
    }
    let numbers = values.iter().map(|value| match value {
        Literal::Number(units) => Some(*units),
        _ => None,
    });
    let (score, correlation) = if let Some(numbers) = numbers.collect::<Option<Vec<i64>>>() {
        let x = ranks(&numbers);
        let correlation = if syy == 0.0 {
            0.0
        } else {
            product_sum(&x, &y) / (product_sum(&x, &x) * syy).sqrt()
        };
        (correlation.abs(), Some(correlation))
    } else {
        let squares = groups.values().map(|(sum, count)| {
            let square = i128::from(*sum) * i128::from(*sum);
            square as f64 / *count as f64
        });
        let between = squares.fold(0.0, |sum, x| sum + x);
        (
            if syy == 0.0 {
                0.0
            } else {
                (between / syy).sqrt()
            },
            None,
        )
    };
    Some(Score {
        param,
        runs: values.len(),
        values: groups.len(),
        score,
        correlation,
    })
}

pub fn importance(store: &Store, runs: &[&Run], metric: &Metric) -> Result<Table> {
    let mut targets = Vec::new();
    for run in runs {
        let value = Evaluator { store }.statistic(run, &metric.name, metric.statistic)?;
        if let Some(value) = value {
            targets.push((*run, millionths(value)));
        }
    }
    let kept: Vec<&Run> = targets.iter().map(|(run, _)| *run).collect();
    let params = names_of(&kept, |run| &run.params);
    let mut scores: Vec<Score> = params
        .iter()
        .filter_map(|param| score(param, &targets))
        .collect();
    scores.sort_by(|a, b| millionths(b.score).total_cmp(&millionths(a.score)));

    let mut table = Table::new(["param", "kind", "runs", "values", "score", "correlation"]);
    for score in scores {
        let kind = if score.correlation.is_some() {
            "rank"
        } else {
            "groups"
        };
        table.rows.push(vec![
            Some(score.param.to_string()),
            Some(kind.to_string()),
            Some(score.runs.to_string()),
            Some(score.values.to_string()),
            Some(real_text(score.score)),
            score.correlation.map(real_text),
        ]);
    }
    Ok(table)
}
