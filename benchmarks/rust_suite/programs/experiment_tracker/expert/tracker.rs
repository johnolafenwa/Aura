//! Projects, runs and sweeps in memory, and what each operation does to them.

use crate::ast::{Metric, State};
use crate::changes::Op;
use crate::error::{Fault, Result};
use crate::points::{Points, Summary};
use crate::segment::ChunkPlace;
use crate::value::Literal;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub hash: [u8; 32],
    pub size: u64,
}

/// The points of a metric: chunks in segments, then those that are not there yet.
pub struct Series {
    pub summary: Summary,
    pub chunks: Vec<ChunkPlace>,
    pub recent: Points,
    /// What is known about the recent points, if there are any.
    pub recent_summary: Option<Summary>,
    /// The chunk of the recent points, if one change added them all and it was kept.
    pub body: Vec<u8>,
}

impl Series {
    fn new(summary: Summary) -> Series {
        Series {
            summary,
            chunks: Vec::new(),
            recent: Points::default(),
            recent_summary: None,
            body: Vec::new(),
        }
    }

    /// Notes that all points are in segments now.
    pub fn settle(&mut self) {
        self.recent = Points::default();
        self.recent_summary = None;
        self.body = Vec::new();
    }
}

pub struct Run {
    pub id: u64,
    pub project: usize,
    pub parent: Option<u64>,
    /// How many runs are above this one.
    pub depth: u64,
    /// In ascending order.
    pub children: Vec<u64>,
    pub name: String,
    pub state: State,
    pub created: u64,
    pub ended: Option<u64>,
    pub params: BTreeMap<String, Literal>,
    pub tags: BTreeMap<String, String>,
    pub metrics: BTreeMap<String, Series>,
    pub artefacts: BTreeMap<String, Vec<Version>>,
}

pub struct Trial {
    pub rung: u64,
    pub values: Vec<Literal>,
    pub run: Option<u64>,
}

pub enum Method {
    Grid,
    Random,
    Halving {
        rounds: u64,
        keep: u64,
        highest: bool,
        metric: Metric,
    },
}

pub struct Sweep {
    pub name: String,
    pub project: usize,
    pub method: Method,
    pub axes: Vec<String>,
    pub trials: Vec<Trial>,
}

pub struct Tracker {
    pub projects: Vec<String>,
    pub runs: BTreeMap<u64, Run>,
    pub sweeps: Vec<Sweep>,
    pub clock: u64,
    pub next_run: u64,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker {
            projects: Vec::new(),
            runs: BTreeMap::new(),
            sweeps: Vec::new(),
            clock: 0,
            next_run: 1,
        }
    }

    pub fn project(&self, name: &str) -> Result<usize> {
        let position = self.projects.iter().position(|project| project == name);
        position.ok_or(Fault::NoProject)
    }

    pub fn run(&self, id: u64) -> Result<&Run> {
        self.runs.get(&id).ok_or(Fault::NoRun)
    }

    pub fn sweep(&self, name: &str) -> Result<usize> {
        let position = self.sweeps.iter().position(|sweep| sweep.name == name);
        position.ok_or(Fault::NoSweep)
    }

    /// The runs of a project in ascending order.
    pub fn project_runs(&self, project: usize) -> impl Iterator<Item = &Run> {
        self.runs.values().filter(move |run| run.project == project)
    }

    /// A run and all runs below it, each before its children.
    pub fn family(&self, id: u64) -> Vec<u64> {
        let mut found = vec![id];
        let mut next = 0;
        while next < found.len() {
            let children = &self.runs[&found[next]].children;
            found.extend_from_slice(children);
            next += 1;
        }
        found
    }

    fn known_run(&mut self, id: u64) -> Result<&mut Run> {
        self.runs.get_mut(&id).ok_or(Fault::Corrupt)
    }

    /// Does an operation. One that doesn't fit what is there is `corrupt`.
    pub fn apply(&mut self, op: Op) -> Result<()> {
        match op {
            Op::Project(name) => {
                if self.projects.contains(&name) {
                    return Err(Fault::Corrupt);
                }
                self.projects.push(name);
            }
            Op::Start {
                run,
                project,
                parent,
                time,
                name,
            } => {
                if project >= self.projects.len() || run < self.next_run {
                    return Err(Fault::Corrupt);
                }
                let mut depth = 0;
                if let Some(parent) = parent {
                    let parent = self.known_run(parent)?;
                    parent.children.push(run);
                    depth = parent.depth + 1;
                }
                self.next_run = run.checked_add(1).ok_or(Fault::Corrupt)?;
                self.clock = self.clock.max(time);
                self.runs.insert(
                    run,
                    Run {
                        id: run,
                        project,
                        parent,
                        depth,
                        children: Vec::new(),
                        name,
                        state: State::Running,
                        created: time,
                        ended: None,
                        params: BTreeMap::new(),
                        tags: BTreeMap::new(),
                        metrics: BTreeMap::new(),
                        artefacts: BTreeMap::new(),
                    },
                );
            }
            Op::Params(run, params) => self.known_run(run)?.params.extend(params),
            Op::Tags(run, tags) => self.known_run(run)?.tags.extend(tags),
            Op::Points(run, metric, new) => self.add_points(run, &metric, new.points, new.body)?,
            Op::End(run, state, time) => {
                let run = self.known_run(run)?;
                run.state = state;
                run.ended = Some(time);
                self.clock = self.clock.max(time);
            }
            Op::Artefact(run, name, version) => {
                let run = self.known_run(run)?;
                run.artefacts.entry(name).or_default().push(version);
            }
            Op::Delete(id) => {
                if let Some(parent) = self.known_run(id)?.parent {
                    self.known_run(parent)?
                        .children
                        .retain(|child| *child != id);
                }
                for id in self.family(id) {
                    self.runs.remove(&id);
                }
            }
            Op::Sweep(sweep) => {
                let taken = self.sweeps.iter().any(|other| other.name == sweep.name);
                if taken || sweep.project >= self.projects.len() {
                    return Err(Fault::Corrupt);
                }
                self.sweeps.push(sweep);
            }
            Op::Trial { sweep, trial, run } => {
                let sweep = self.sweeps.get_mut(sweep).ok_or(Fault::Corrupt)?;
                sweep.trials.get_mut(trial).ok_or(Fault::Corrupt)?.run = Some(run);
            }
            Op::Rung(sweep, kept) => {
                let sweep = self.sweeps.get_mut(sweep).ok_or(Fault::Corrupt)?;
                for position in kept {
                    let trial = sweep.trials.get(position).ok_or(Fault::Corrupt)?;
                    sweep.trials.push(Trial {
                        rung: trial.rung + 1,
                        values: trial.values.clone(),
                        run: None,
                    });
                }
            }
            Op::Clock(time) => self.clock = time,
        }
        Ok(())
    }

    fn add_points(&mut self, run: u64, metric: &str, points: Points, body: Vec<u8>) -> Result<()> {
        if self.known_run(run)?.metrics.contains_key(metric) {
            return self.log_points(run, metric, &points);
        }
        let summary = Summary::of(&points.steps, &points.values);
        let mut series = Series::new(summary);
        series.recent = points;
        series.recent_summary = Some(summary);
        series.body = body;
        self.known_run(run)?
            .metrics
            .insert(metric.to_string(), series);
        Ok(())
    }

    /// Adds points that come after those that are there.
    pub fn log_points(&mut self, run: u64, metric: &str, points: &Points) -> Result<()> {
        let run = self.known_run(run)?;
        let summary = Summary::of(&points.steps, &points.values);
        let Some(series) = run.metrics.get_mut(metric) else {
            let mut series = Series::new(summary);
            series.recent = points.clone();
            series.recent_summary = Some(summary);
            run.metrics.insert(metric.to_string(), series);
            return Ok(());
        };
        if series.summary.last_step >= summary.first_step {
            return Err(Fault::Corrupt);
        }
        series.summary.extend(&summary);
        match &mut series.recent_summary {
            Some(known) => known.extend(&summary),
            None => series.recent_summary = Some(summary),
        }
        series.recent.append(&points.steps, &points.values);
        series.body.clear();
        Ok(())
    }

    /// Adds a chunk that a segment holds. Chunks of runs that are deleted are ignored.
    pub fn add_chunk(&mut self, run: u64, metric: String, place: ChunkPlace) -> Result<()> {
        let Some(run) = self.runs.get_mut(&run) else {
            return Ok(());
        };
        match run.metrics.get_mut(&metric) {
            Some(series) => {
                if series.summary.last_step >= place.summary.first_step {
                    return Err(Fault::Corrupt);
                }
                series.summary.extend(&place.summary);
                series.chunks.push(place);
            }
            None => {
                let mut series = Series::new(place.summary);
                series.chunks.push(place);
                run.metrics.insert(metric, series);
            }
        }
        Ok(())
    }
}
