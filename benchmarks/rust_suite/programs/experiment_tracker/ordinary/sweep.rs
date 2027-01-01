//! Plans sweeps: the trials of a grid, random ones, and which of them go on.

use crate::ast::{self, Axis, Domain, Scale};
use crate::error::{Fault, Result};
use crate::expr::Evaluator;
use crate::number::{millionths, real, round_units, UNIT};
use crate::random::{Random, MODULUS};
use crate::store::Store;
use crate::table::Table;
use crate::tracker::{Method, Sweep, Trial};
use crate::value::Literal;
use std::collections::BTreeMap;

const MAX_TRIALS: usize = 100_000;
/// The parameter that a halving sweep adds.
const BUDGET: &str = "budget";

/// Makes a sweep with its first trials, after all checks.
pub fn plan(
    store: &Store,
    name: &str,
    project: &str,
    method: &ast::Method,
    axes: &[Axis],
) -> Result<Sweep> {
    let project = store.tracker.project(project)?;
    if store.tracker.sweep(name).is_ok() {
        return Err(Fault::Duplicate);
    }
    let names: Vec<String> = axes.iter().map(|axis| axis.name.clone()).collect();
    let twice = (1..names.len()).any(|i| names[..i].contains(&names[i]));
    if twice || names.iter().any(|name| name == BUDGET) {
        return Err(Fault::Duplicate);
    }
    for axis in axes {
        check_axis(axis, method)?;
    }
    let (method, rows) = match method {
        ast::Method::Grid => (Method::Grid, grid(axes)?),
        ast::Method::Random {
            trials,
            seed,
            halving,
        } => {
            let method = match halving {
                None => Method::Random,
                Some(halving) => Method::Halving {
                    rounds: halving.rounds,
                    keep: halving.keep,
                    highest: halving.highest,
                    metric: halving.metric.clone(),
                },
            };
            let mut random = Random::new(*seed);
            let mut row = || {
                axes.iter()
                    .map(|axis| draw(&axis.domain, random.draw()))
                    .collect()
            };
            (method, (0..*trials).map(|_| row()).collect())
        }
    };
    let trials = rows.into_iter().map(|values| Trial {
        rung: 0,
        values,
        run: None,
    });
    Ok(Sweep {
        name: name.to_string(),
        project,
        method,
        axes: names,
        trials: trials.collect(),
    })
}

fn check_axis(axis: &Axis, method: &ast::Method) -> Result<()> {
    let Domain::Between(low, high, scale) = axis.domain else {
        return Ok(());
    };
    if let ast::Method::Grid = method {
        return Err(Fault::Type);
    }
    if low >= high || scale == Scale::Log && low <= 0 {
        return Err(Fault::Range);
    }
    if scale == Scale::Whole && (low % UNIT != 0 || high % UNIT != 0) {
        return Err(Fault::Type);
    }
    Ok(())
}

/// Every combination, the last axis changing fastest.
fn grid(axes: &[Axis]) -> Result<Vec<Vec<Literal>>> {
    let mut rows: Vec<Vec<Literal>> = vec![Vec::new()];
    for axis in axes {
        let Domain::Choice(choices) = &axis.domain else {
            return Err(Fault::Type);
        };
        if rows.len() * choices.len() > MAX_TRIALS {
            return Err(Fault::Range);
        }
        let longer = rows.iter().flat_map(|row| {
            choices
                .iter()
                .map(move |choice| row.iter().chain([choice]).cloned().collect())
        });
        rows = longer.collect();
    }
    Ok(rows)
}

/// The value of an axis for a random number.
fn draw(domain: &Domain, g: u64) -> Literal {
    let (low, high, scale) = match domain {
        Domain::Choice(choices) => return choices[g as usize % choices.len()].clone(),
        Domain::Between(low, high, scale) => (*low, *high, *scale),
    };
    if scale == Scale::Whole {
        let (low, high) = (low / UNIT, high / UNIT);
        return Literal::Number((low + g as i64 % (high - low + 1)) * UNIT);
    }
    let u = g as f64 / MODULUS as f64;
    let (from, to) = (real(low), real(high));
    let units = if scale == Scale::Log {
        nine_digits(round_units((from.ln() + u * (to.ln() - from.ln())).exp()))
    } else {
        round_units(from + u * (to - from))
    };
    Literal::Number(units.clamp(low, high))
}

/// Positive units with zeros after the first nine digits, rounded. This hides how `exp` differs
/// between libraries.
fn nine_digits(units: i64) -> i64 {
    let mut scale = 1;
    while units / scale >= 1_000_000_000 {
        scale *= 10;
    }
    (units + scale / 2) / scale * scale
}

/// The first trial without a run, and its parameters.
pub fn next_trial(sweep: &Sweep) -> Result<(usize, BTreeMap<String, Literal>)> {
    let position = sweep.trials.iter().position(|trial| trial.run.is_none());
    let position = position.ok_or(Fault::Done)?;
    let trial = &sweep.trials[position];
    let values = trial.values.iter().cloned();
    let mut params: BTreeMap<String, Literal> = sweep.axes.iter().cloned().zip(values).collect();
    if let Method::Halving { keep, .. } = sweep.method {
        let most = UNIT as u64;
        let budget = (0..trial.rung).fold(1, |budget, _| most.min(budget * keep));
        params.insert(BUDGET.to_string(), Literal::Number(budget as i64 * UNIT));
    }
    Ok((position, params))
}

/// The number of the next rung and the trials that go on to it, the best one first.
pub fn next_rung(store: &Store, sweep: &Sweep) -> Result<(u64, Vec<usize>)> {
    let Method::Halving {
        rounds,
        keep,
        highest,
        metric,
    } = &sweep.method
    else {
        return Err(Fault::Type);
    };
    let rung = sweep.trials.last().map_or(0, |trial| trial.rung);
    if rung + 1 >= *rounds {
        return Err(Fault::Done);
    }
    let first = sweep.trials.partition_point(|trial| trial.rung < rung);
    let mut results = Vec::new();
    for (position, trial) in sweep.trials.iter().enumerate().skip(first) {
        let run = store.tracker.runs.get(&trial.run.ok_or(Fault::State)?);
        if run.is_some_and(|run| run.state == ast::State::Running) {
            return Err(Fault::State);
        }
        results.push((position, run));
    }
    let evaluator = Evaluator { store };
    let mut ranked = Vec::with_capacity(results.len());
    for (position, run) in results {
        let value = match run {
            Some(run) => evaluator.statistic(run, &metric.name, metric.statistic)?,
            None => None,
        };
        let value = value.map(|value| {
            if *highest {
                -millionths(value)
            } else {
                millionths(value)
            }
        });
        ranked.push((value.unwrap_or(f64::INFINITY), position));
    }
    ranked.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("results are not NaN"));
    ranked.truncate((ranked.len() / *keep as usize).max(1));
    Ok((
        rung + 1,
        ranked.into_iter().map(|(_, position)| position).collect(),
    ))
}

pub fn trials_table(store: &Store, sweep: &Sweep) -> Table {
    let fixed = ["trial", "rung", "run", "state"].map(String::from);
    let mut table = Table::new(fixed.into_iter().chain(sweep.axes.iter().cloned()));
    for (i, trial) in sweep.trials.iter().enumerate() {
        let state = match trial.run {
            None => "waiting",
            Some(id) => store
                .tracker
                .runs
                .get(&id)
                .map_or("deleted", |run| run.state.name()),
        };
        let fixed = [
            Some((i + 1).to_string()),
            Some(trial.rung.to_string()),
            trial.run.map(|id| id.to_string()),
            Some(state.to_string()),
        ];
        let values = trial.values.iter().map(|value| Some(value.plain_text()));
        table.rows.push(fixed.into_iter().chain(values).collect());
    }
    table
}
