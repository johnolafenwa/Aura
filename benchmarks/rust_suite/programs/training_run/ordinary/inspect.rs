//! Reports on the files of runs: which checkpoints are good, whether two runs are the same, and
//! what a log says.

use std::collections::BTreeMap;
use std::path::Path;

use crate::checkpoint::{self, MODEL, OPTIMIZER, STATE};
use crate::config::Config;
use crate::dataset::Dataset;
use crate::error::{read, read_text, Error, Result};
use crate::json::Json;
use crate::model::parameters;

/// One line for each checkpoint of a run.
pub fn checkpoints(root: &Path, run: &str) -> Result<Vec<String>> {
    let run = root.join(run);
    let config = Config::parse(&read(&run.join("config.toml"))?)?;
    let dataset = Dataset::open(&root.join(&config.data_path))?;
    let parameters = parameters(&config, dataset.vocabulary.size());
    let mut lines = Vec::new();
    for step in checkpoint::steps(&run)? {
        lines.push(match checkpoint::read_checkpoint(&run, step, &parameters) {
            Err(Error::Fault(_, Some(reason))) => format!("step={step} {reason}"),
            _ => format!("step={step} good"),
        });
    }
    if lines.is_empty() {
        lines.push("none".into());
    }
    Ok(lines)
}

/// Whether two runs are the same, or the first difference.
pub fn compare(root: &Path, left: &str, right: &str) -> Result<String> {
    let (left, right) = (root.join(left), root.join(right));
    let config = read(&left.join("config.toml"))?;
    let data_path = Config::parse(&config)?.data_path;
    if config != read(&right.join("config.toml"))? {
        return Ok("different: config".into());
    }
    Dataset::open(&root.join(data_path))?;
    let logs = [
        read_text(&left.join("log.jsonl"))?,
        read_text(&right.join("log.jsonl"))?,
    ];
    let [mut a, mut b] = logs.each_ref().map(|log| log.split('\n'));
    let mut number = 1;
    loop {
        match (a.next(), b.next()) {
            (None, None) => break,
            (a, b) if a != b => return Ok(format!("different: log line {number}")),
            _ => number += 1,
        }
    }
    let step = checkpoint::steps(&left)?.last().copied();
    if checkpoint::steps(&right)?.last().copied() != step {
        return Ok("different: step".into());
    }
    if let Some(step) = step {
        for name in [MODEL, OPTIMIZER, STATE] {
            let file = |run: &Path| read(&checkpoint::directory(run, step).join(name));
            if file(&left)? != file(&right)? {
                return Ok(format!("different: {name}"));
            }
        }
    }
    Ok(format!("same step={}", step.unwrap_or(0)))
}

/// The losses of one kind of event, by step.
#[derive(Default)]
struct Curve(Vec<(u64, f64)>);

impl Curve {
    fn line(&self, name: &str) -> Option<String> {
        let (first, last) = (self.0.first()?, self.0.last()?);
        let lowest = self
            .0
            .iter()
            .reduce(|best, point| if point.1 < best.1 { point } else { best })?;
        let point = |&(step, loss): &(u64, f64)| format!("{step}:{loss:.3}");
        Some(format!(
            "{name} first={} last={} lowest={}",
            point(first),
            point(last),
            point(lowest)
        ))
    }
}

/// The counts and the losses of a log.
pub fn summary(log: &str) -> Result<Vec<String>> {
    let (full, partial) = log
        .rsplit_once('\n')
        .map_or((None, log), |(full, rest)| (Some(full), rest));
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut steps, mut evaluations) = (Curve::default(), Curve::default());
    let mut events = 0;
    for line in full.into_iter().flat_map(|full| full.split('\n')) {
        events += 1;
        let (event, point) =
            read_event(line).ok_or_else(|| Error::new("log", format!("line {events}")))?;
        match event.as_str() {
            "step" => steps.0.extend(point),
            "evaluation" => evaluations.0.extend(point),
            _ => {}
        }
        *counts.entry(event).or_default() += 1;
    }
    let mut first = format!(
        "events={events} partial={}",
        usize::from(!partial.is_empty())
    );
    for (event, count) in &counts {
        first += &format!(" {event}={count}");
    }
    let curves = [steps.line("step"), evaluations.line("evaluation")];
    Ok(std::iter::once(first)
        .chain(curves.into_iter().flatten())
        .collect())
}

/// The name of an event, and its step and loss if it is one that has them.
fn read_event(line: &str) -> Option<(String, Option<(u64, f64)>)> {
    let value = Json::parse(line)?;
    let fields = value.as_object()?;
    let event = fields.get("event")?.as_text()?.to_string();
    let step = fields.get("step").and_then(Json::as_count);
    if step.is_none() && event != "start" {
        return None;
    }
    let point = match event.as_str() {
        "step" | "evaluation" => Some((step?, fields.get("loss")?.as_float()?)),
        _ => None,
    };
    Some((event, point))
}
