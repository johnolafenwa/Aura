//! Reports as HTML.

use crate::ast::{Chart, Metric, Smooth, State};
use crate::chart;
use crate::compare::{importance, names_of};
use crate::error::{Fault, Result};
use crate::export::runs_table;
use crate::expr::Evaluator;
use crate::store::Store;
use crate::tracker::Run;
use crate::value::escaped;

const STYLE: &str = "body{font-family:sans-serif;margin:2em}table{border-collapse:collapse}\
                     td,th{border:1px solid #ccc;padding:2px 6px;text-align:left}";
/// How many runs are in the table and in the charts.
const TABLE_RUNS: usize = 100;
const CHART_RUNS: usize = 20;

pub fn report(store: &Store, project: &str, title: &str, by: Option<&Metric>) -> Result<String> {
    let project = store.tracker.project(project)?;
    let runs: Vec<&Run> = store.tracker.project_runs(project).collect();
    let title = escaped(title);
    let states = State::ALL.map(|state| {
        let count = runs.iter().filter(|run| run.state == state).count();
        format!("{count} {}", state.name())
    });
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n\
         <h1>{title}</h1>\n<p>{} runs: {}</p>\n<h2>Runs</h2>\n",
        runs.len(),
        states.join(", ")
    );
    out += &runs_table(&runs, TABLE_RUNS).html();
    if let Some(metric) = by {
        out += &format!("<h2>What matters for {}</h2>\n", metric.column());
        out += &importance(store, &runs, metric)?.html();
    }
    let first = &runs[..runs.len().min(CHART_RUNS)];
    for metric in names_of(&runs, |run| &run.metrics) {
        let chart = Chart {
            metric: metric.to_string(),
            band: None,
            smooth: Smooth::None,
            points: 200,
            log: false,
            size: (640, 400),
            title: None,
        };
        match chart::draw(Evaluator { store }, first, &chart) {
            Ok(drawing) => out += &format!("<h2>{metric}</h2>\n{}", drawing.svg),
            Err(Fault::Empty) => {}
            Err(fault) => return Err(fault),
        }
    }
    out += "</body>\n</html>\n";
    Ok(out)
}
