//! The operations that a change of the store is made of, and their bytes.

use crate::ast::{Metric, State};
use crate::bytes::{put_string, put_varint, put_zigzag, Reader};
use crate::chunk::{self, Encoder, KEEP_BODY};
use crate::error::{Fault, Result};
use crate::points::Points;
use crate::statistics::Statistic;
use crate::tracker::{Method, Sweep, Trial, Version};
use crate::value::Literal;
use std::collections::BTreeMap;

/// Points with the chunk that they make, if it is worth keeping.
pub struct NewPoints {
    pub points: Points,
    pub body: Vec<u8>,
}

pub enum Op {
    Project(String),
    Start {
        run: u64,
        project: usize,
        parent: Option<u64>,
        time: u64,
        name: String,
    },
    Params(u64, BTreeMap<String, Literal>),
    Tags(u64, BTreeMap<String, String>),
    Points(u64, String, NewPoints),
    End(u64, State, u64),
    Artefact(u64, String, Version),
    Delete(u64),
    Sweep(Sweep),
    Trial {
        sweep: usize,
        trial: usize,
        run: u64,
    },
    Rung(usize, Vec<usize>),
    Clock(u64),
}

impl Op {
    /// Adds the bytes of the operation. Large chunks are kept for the next checkpoint.
    pub fn encode(&mut self, out: &mut Vec<u8>, encoder: &mut Encoder) {
        match self {
            Op::Project(name) => put_project(out, name),
            Op::Start {
                run,
                project,
                parent,
                time,
                name,
            } => put_start(out, *run, *project, *parent, *time, name),
            Op::Params(run, params) => put_params(out, *run, params),
            Op::Tags(run, tags) => put_tags(out, *run, tags),
            Op::Points(run, metric, new) => {
                let body = put_points(out, *run, metric, &new.points, encoder);
                if new.points.len() >= KEEP_BODY {
                    new.body = out[body..].to_vec();
                }
            }
            Op::End(run, state, time) => put_end(out, *run, *state, *time),
            Op::Artefact(run, name, version) => put_artefact(out, *run, name, version),
            Op::Delete(run) => put_code(out, 8, &[*run]),
            Op::Sweep(sweep) => put_sweep(out, sweep),
            Op::Trial { sweep, trial, run } => put_trial(out, *sweep, *trial, *run),
            Op::Rung(sweep, kept) => {
                put_code(out, 11, &[*sweep as u64, kept.len() as u64]);
                for trial in kept {
                    put_varint(out, *trial as u64);
                }
            }
            Op::Clock(time) => put_clock(out, *time),
        }
    }

    pub fn decode(reader: &mut Reader, packed: &mut Vec<u64>) -> Result<Op> {
        Ok(match reader.byte()? {
            1 => Op::Project(reader.string()?),
            2 => Op::Start {
                run: reader.varint()?,
                project: reader.size()?,
                parent: Some(reader.varint()?).filter(|run| *run > 0),
                time: reader.varint()?,
                name: reader.string()?,
            },
            3 => {
                let run = reader.varint()?;
                let pairs =
                    (0..reader.varint()?).map(|_| Ok((reader.string()?, decode_value(reader)?)));
                Op::Params(run, pairs.collect::<Result<_>>()?)
            }
            4 => {
                let run = reader.varint()?;
                let pairs = (0..reader.varint()?).map(|_| Ok((reader.string()?, reader.string()?)));
                Op::Tags(run, pairs.collect::<Result<_>>()?)
            }
            5 => {
                let (run, metric) = (reader.varint()?, reader.string()?);
                let (mut points, rest) = (Points::default(), reader.rest());
                chunk::decode(reader, &mut points, true, packed)?;
                let mut body = Vec::new();
                if points.len() >= KEEP_BODY {
                    body.extend_from_slice(&rest[..rest.len() - reader.rest().len()]);
                }
                Op::Points(run, metric, NewPoints { points, body })
            }
            6 => {
                let run = reader.varint()?;
                let state = match reader.varint()? {
                    1 => State::Finished,
                    2 => State::Failed,
                    3 => State::Killed,
                    _ => return Err(Fault::Corrupt),
                };
                Op::End(run, state, reader.varint()?)
            }
            7 => Op::Artefact(
                reader.varint()?,
                reader.string()?,
                Version {
                    hash: reader.array()?,
                    size: reader.varint()?,
                },
            ),
            8 => Op::Delete(reader.varint()?),
            9 => Op::Sweep(decode_sweep(reader)?),
            10 => Op::Trial {
                sweep: reader.size()?,
                trial: reader.size()?,
                run: reader.varint()?,
            },
            11 => {
                let sweep = reader.size()?;
                let kept = (0..reader.varint()?).map(|_| reader.size());
                Op::Rung(sweep, kept.collect::<Result<_>>()?)
            }
            12 => Op::Clock(reader.varint()?),
            _ => return Err(Fault::Corrupt),
        })
    }
}

fn put_code(out: &mut Vec<u8>, code: u8, numbers: &[u64]) {
    out.push(code);
    for number in numbers {
        put_varint(out, *number);
    }
}

pub fn put_project(out: &mut Vec<u8>, name: &str) {
    out.push(1);
    put_string(out, name);
}

pub fn put_start(
    out: &mut Vec<u8>,
    run: u64,
    project: usize,
    parent: Option<u64>,
    time: u64,
    name: &str,
) {
    put_code(out, 2, &[run, project as u64, parent.unwrap_or(0), time]);
    put_string(out, name);
}

pub fn put_params(out: &mut Vec<u8>, run: u64, params: &BTreeMap<String, Literal>) {
    put_code(out, 3, &[run, params.len() as u64]);
    for (name, value) in params {
        put_string(out, name);
        put_value(out, value);
    }
}

pub fn put_tags(out: &mut Vec<u8>, run: u64, tags: &BTreeMap<String, String>) {
    put_code(out, 4, &[run, tags.len() as u64]);
    for (name, text) in tags {
        put_string(out, name);
        put_string(out, text);
    }
}

/// Gives the position where the chunk starts.
pub fn put_points(
    out: &mut Vec<u8>,
    run: u64,
    metric: &str,
    points: &Points,
    encoder: &mut Encoder,
) -> usize {
    put_code(out, 5, &[run]);
    put_string(out, metric);
    let body = out.len();
    encoder.encode(out, &points.steps, &points.values);
    body
}

pub fn put_end(out: &mut Vec<u8>, run: u64, state: State, time: u64) {
    let code = match state {
        State::Running => unreachable!("a run ends in another state"),
        State::Finished => 1,
        State::Failed => 2,
        State::Killed => 3,
    };
    put_code(out, 6, &[run, code, time]);
}

pub fn put_artefact(out: &mut Vec<u8>, run: u64, name: &str, version: &Version) {
    put_code(out, 7, &[run]);
    put_string(out, name);
    out.extend_from_slice(&version.hash);
    put_varint(out, version.size);
}

pub fn put_sweep(out: &mut Vec<u8>, sweep: &Sweep) {
    out.push(9);
    put_string(out, &sweep.name);
    put_varint(out, sweep.project as u64);
    match &sweep.method {
        Method::Grid => put_method(out, 1, "", ""),
        Method::Random => put_method(out, 2, "", ""),
        Method::Halving {
            rounds,
            keep,
            highest,
            metric,
        } => {
            put_varint(out, 3);
            put_varint(out, *rounds);
            put_varint(out, *keep);
            put_varint(out, u64::from(*highest));
            put_string(out, &metric.name);
            put_string(out, metric.written.as_deref().unwrap_or("last"));
        }
    }
    put_varint(out, sweep.axes.len() as u64);
    for name in &sweep.axes {
        put_string(out, name);
    }
    put_varint(out, sweep.trials.len() as u64);
    for trial in &sweep.trials {
        put_varint(out, trial.rung);
        for value in &trial.values {
            put_value(out, value);
        }
    }
}

/// A method without rungs.
fn put_method(out: &mut Vec<u8>, code: u64, metric: &str, statistic: &str) {
    for number in [code, 0, 0, 0] {
        put_varint(out, number);
    }
    put_string(out, metric);
    put_string(out, statistic);
}

pub fn put_trial(out: &mut Vec<u8>, sweep: usize, trial: usize, run: u64) {
    put_code(out, 10, &[sweep as u64, trial as u64, run]);
}

pub fn put_clock(out: &mut Vec<u8>, time: u64) {
    put_code(out, 12, &[time]);
}

fn put_value(out: &mut Vec<u8>, value: &Literal) {
    match value {
        Literal::Number(units) => {
            out.push(1);
            put_zigzag(out, *units);
        }
        Literal::Bool(false) => out.push(2),
        Literal::Bool(true) => out.push(3),
        Literal::Text(text) => {
            out.push(4);
            put_string(out, text);
        }
    }
}

fn decode_value(reader: &mut Reader) -> Result<Literal> {
    Ok(match reader.byte()? {
        1 => Literal::Number(reader.zigzag()?),
        2 => Literal::Bool(false),
        3 => Literal::Bool(true),
        4 => Literal::Text(reader.string()?),
        _ => return Err(Fault::Corrupt),
    })
}

fn decode_sweep(reader: &mut Reader) -> Result<Sweep> {
    let name = reader.string()?;
    let project = reader.size()?;
    let method = reader.varint()?;
    let (rounds, keep) = (reader.varint()?, reader.varint()?);
    let highest = reader.varint()? != 0;
    let (metric, statistic) = (reader.string()?, reader.string()?);
    let method = match method {
        1 => Method::Grid,
        2 => Method::Random,
        3 => Method::Halving {
            rounds,
            keep: Some(keep).filter(|keep| *keep > 0).ok_or(Fault::Corrupt)?,
            highest,
            metric: Metric {
                name: metric,
                statistic: Statistic::from_text(&statistic).map_err(|_| Fault::Corrupt)?,
                written: Some(statistic),
            },
        },
        _ => return Err(Fault::Corrupt),
    };
    let axes: Vec<String> = (0..reader.varint()?)
        .map(|_| reader.string())
        .collect::<Result<_>>()?;
    let trials = (0..reader.varint()?).map(|_| {
        Ok(Trial {
            rung: reader.varint()?,
            values: axes
                .iter()
                .map(|_| decode_value(reader))
                .collect::<Result<_>>()?,
            run: None,
        })
    });
    let trials = trials.collect::<Result<_>>()?;
    Ok(Sweep {
        name,
        project,
        method,
        axes,
        trials,
    })
}
