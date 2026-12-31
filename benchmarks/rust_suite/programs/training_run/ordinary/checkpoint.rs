//! Checkpoints: the model, the optimizer and the state of a run, in a directory for each step.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use ndarray::Array2;

use crate::error::{list, read, remove, Error, Result};
use crate::json::{quote, Json};
use crate::model::{matrix, Model, Parameter};
use crate::optimizer::Optimizer;
use crate::random::{fnv, hex, MODULUS};
use crate::tensors::{self, Tensor};

pub const MODEL: &str = "model.safetensors";
pub const OPTIMIZER: &str = "optimizer.safetensors";
pub const STATE: &str = "state.json";

/// Where a run stands, but for its numbers.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub bad: usize,
    pub best_checkpoint: usize,
    /// `None` before the first evaluation.
    pub best_loss: Option<f64>,
    pub best_step: usize,
    pub clipped: usize,
    pub dropout: u64,
    pub epoch: usize,
    pub evaluations: usize,
    pub finished: bool,
    pub log_bytes: u64,
    pub position: usize,
    pub step: usize,
    pub tokens: usize,
}

/// All that a checkpoint holds.
pub struct Checkpoint {
    pub state: State,
    pub values: Vec<Array2<f32>>,
    pub first: Vec<Array2<f32>>,
    pub second: Vec<Array2<f32>>,
}

impl State {
    fn to_json(&self, hashes: [u64; 2]) -> String {
        let best_loss = self
            .best_loss
            .map_or("null".to_string(), |loss| format!("{loss:?}"));
        let State {
            bad,
            best_checkpoint,
            best_step,
            clipped,
            dropout,
            epoch,
            evaluations,
            ..
        } = self;
        let State {
            finished,
            log_bytes,
            position,
            step,
            tokens,
            ..
        } = self;
        let [model, optimizer] = hashes.map(|hash| quote(&hex(hash)));
        format!(
            "{{\"bad\":{bad},\"best_checkpoint\":{best_checkpoint},\"best_loss\":{best_loss},\
             \"best_step\":{best_step},\"clipped\":{clipped},\"dropout\":{dropout},\"epoch\":{epoch},\
             \"evaluations\":{evaluations},\"finished\":{finished},\
             \"hashes\":{{\"{MODEL}\":{model},\"{OPTIMIZER}\":{optimizer}}},\"log_bytes\":{log_bytes},\
             \"position\":{position},\"step\":{step},\"tokens\":{tokens},\"version\":1}}\n"
        )
    }

    /// The state of `state.json` and the hashes of the two other files.
    fn from_json(data: &[u8], step: usize) -> Option<(State, [String; 2])> {
        let value = Json::parse(std::str::from_utf8(data).ok()?)?;
        let fields = value.as_object().filter(|fields| fields.len() == 15)?;
        let count = |name: &str| fields.get(name)?.as_count();
        let place = |name: &str| count(name).map(|value| value as usize);
        let hashes = fields
            .get("hashes")?
            .as_object()
            .filter(|hashes| hashes.len() == 2)?;
        let hash = |name: &str| Some(hashes.get(name)?.as_text()?.to_string());
        let hashes = [hash(MODEL)?, hash(OPTIMIZER)?];
        let state = State {
            bad: place("bad")?,
            best_checkpoint: place("best_checkpoint")?,
            best_loss: match fields.get("best_loss")? {
                Json::Null => None,
                loss => Some(loss.as_float()?),
            },
            best_step: place("best_step")?,
            clipped: place("clipped")?,
            dropout: count("dropout")?,
            epoch: place("epoch")?,
            evaluations: place("evaluations")?,
            finished: fields.get("finished")?.as_bool()?,
            log_bytes: count("log_bytes")?,
            position: place("position")?,
            step: place("step")?,
            tokens: place("tokens")?,
        };
        let is_good = count("version")? == 1
            && state.step == step
            && (1..MODULUS).contains(&state.dropout)
            && state.bad <= state.evaluations
            && state.best_step <= step
            && state.best_loss.is_some() == (state.evaluations > 0);
        is_good.then_some((state, hashes))
    }
}

fn root(run: &Path) -> PathBuf {
    run.join("checkpoints")
}

pub fn directory(run: &Path, step: usize) -> PathBuf {
    root(run).join(format!("step-{step:08}"))
}

/// The steps of the checkpoints of a run, ascending.
pub fn steps(run: &Path) -> Result<Vec<usize>> {
    let names = list(&root(run))?;
    let step = |name: &String| {
        let digits = name.strip_prefix("step-")?;
        let is_good = digits.len() == 8 && digits.bytes().all(|byte| byte.is_ascii_digit());
        is_good.then(|| digits.parse().ok())?
    };
    Ok(names.iter().filter_map(step).collect())
}

/// Removes what was left of checkpoints that were not completed.
pub fn remove_unfinished(run: &Path) -> Result<()> {
    for name in list(&root(run))? {
        if name.starts_with("tmp-") {
            remove(&root(run).join(name))?;
        }
    }
    Ok(())
}

fn write_synced(path: &Path, data: &[u8]) -> Result<()> {
    let written = File::create(path).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    written.map_err(|_| Error::io(path))
}

/// The file of matrices that belong to parameters.
pub fn model_file(parameters: &[Parameter], values: &[Array2<f32>], step: usize) -> Vec<u8> {
    tensors::write(named(parameters, values, "").collect(), step)
}

fn named<'a>(
    parameters: &'a [Parameter],
    values: &'a [Array2<f32>],
    prefix: &'a str,
) -> impl Iterator<Item = Tensor<'a>> {
    parameters
        .iter()
        .zip(values)
        .map(move |(parameter, value)| Tensor {
            name: format!("{prefix}{}", parameter.name),
            shape: parameter.shape.clone(),
            data: value.as_slice().expect("matrices lie together"),
        })
}

/// Writes a checkpoint beside its place, and moves it there when it is complete.
pub fn write(run: &Path, state: &State, model: &Model, optimizer: &Optimizer) -> Result<()> {
    let model_data = model_file(&model.parameters, &model.values, state.step);
    let moments = named(&model.parameters, &optimizer.first, "m.");
    let moments = moments.chain(named(&model.parameters, &optimizer.second, "v."));
    let optimizer_data = tensors::write(moments.collect(), state.step);
    let state_data = state.to_json([fnv(&model_data), fnv(&optimizer_data)]);
    let half = root(run).join(format!("tmp-step-{:08}", state.step));
    let target = directory(run, state.step);
    if half.exists() {
        remove(&half)?;
    }
    fs::create_dir(&half).map_err(|_| Error::io(&half))?;
    write_synced(&half.join(MODEL), &model_data)?;
    write_synced(&half.join(OPTIMIZER), &optimizer_data)?;
    write_synced(&half.join(STATE), state_data.as_bytes())?;
    if target.exists() {
        remove(&target)?;
    }
    fs::rename(&half, &target).map_err(|_| Error::io(&target))
}

/// Reads and tests the checkpoint of a step. The error is `checkpoint` with the reason.
pub fn read_checkpoint(run: &Path, step: usize, parameters: &[Parameter]) -> Result<Checkpoint> {
    let fault = |reason: &str| Error::new("checkpoint", reason);
    let directory = directory(run, step);
    let part = |name: &str| read(&directory.join(name)).map_err(|_| fault("missing"));
    let (state, hashes) = State::from_json(&part(STATE)?, step).ok_or_else(|| fault("state"))?;
    let hashed = |name: &str, hash: &str| {
        let data = part(name)?;
        if hex(fnv(&data)) == hash {
            Ok(data)
        } else {
            Err(fault("hash"))
        }
    };
    let model_data = hashed(MODEL, &hashes[0])?;
    let optimizer_data = hashed(OPTIMIZER, &hashes[1])?;
    let names = |prefixes: &[&str]| -> Vec<(String, Vec<usize>)> {
        let pairs = prefixes
            .iter()
            .flat_map(|prefix| parameters.iter().map(move |p| (prefix, p)));
        pairs
            .map(|(prefix, p)| (format!("{prefix}{}", p.name), p.shape.clone()))
            .collect()
    };
    let mut model = tensors::read(&model_data, &names(&[""])).ok_or_else(|| fault("tensors"))?;
    let mut moments =
        tensors::read(&optimizer_data, &names(&["m.", "v."])).ok_or_else(|| fault("tensors"))?;
    let take = |found: &mut BTreeMap<String, Vec<f32>>, prefix: &str| {
        let numbers = |p: &Parameter| {
            matrix(
                p,
                found
                    .remove(&format!("{prefix}{}", p.name))
                    .expect("a tested name"),
            )
        };
        parameters.iter().map(numbers).collect::<Vec<_>>()
    };
    Ok(Checkpoint {
        state,
        values: take(&mut model, ""),
        first: take(&mut moments, "m."),
        second: take(&mut moments, "v."),
    })
}
