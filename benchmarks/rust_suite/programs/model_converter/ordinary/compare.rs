//! The command `diff`.

use crate::convert::PIECE;
use crate::error::Result;
use crate::inspect::short;
use crate::kinds::shape_text;
use crate::model::{Model, Tensor, Value};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

/// The pairs of numbers that differ.
#[derive(Default)]
struct Differences {
    count: u64,
    worst: f64,
}

impl Differences {
    fn add(&mut self, first: &[f32], second: &[f32], within: f64) {
        for (&a, &b) in first.iter().zip(second) {
            if a.to_bits() == b.to_bits() {
                continue;
            }
            if a.is_finite() && b.is_finite() {
                let distance = (f64::from(a) - f64::from(b)).abs();
                self.worst = self.worst.max(distance);
                self.count += u64::from(distance > within);
            } else {
                self.count += u64::from(!(a.is_nan() && b.is_nan()));
            }
        }
    }
}

struct Buffers {
    first: Vec<f32>,
    second: Vec<f32>,
}

fn compare_numbers(
    models: (&Model, &Model),
    tensors: (&Tensor, &Tensor),
    within: f64,
    buffers: &mut Buffers,
) -> Result<Differences> {
    models.0.check_scales(tensors.0)?;
    models.1.check_scales(tensors.1)?;
    let mut differences = Differences::default();
    let count = tensors.0.count();
    for start in (0..count).step_by(PIECE) {
        let length = PIECE.min((count - start) as usize);
        let first = &mut buffers.first[..length];
        let second = &mut buffers.second[..length];
        models.0.read(tensors.0, start, first);
        models.1.read(tensors.1, start, second);
        differences.add(first, second, within);
    }
    Ok(differences)
}

pub fn diff(folder: &Path, first: &str, second: &str, within: Option<f64>) -> Result<String> {
    let first = Model::open(folder, first)?;
    let second = Model::open(folder, second)?;
    let others: HashMap<&str, &Tensor> = by_name(&second);
    let known: HashMap<&str, &Tensor> = by_name(&first);
    let mut buffers = Buffers {
        first: vec![0.0; PIECE],
        second: vec![0.0; PIECE],
    };
    let mut out = String::new();
    let (mut same, mut different, mut only_first, mut only_second) = (0, 0, 0, 0);
    for tensor in &first.tensors {
        let name = &tensor.name;
        let Some(&other) = others.get(name.as_str()) else {
            only_first += 1;
            writeln!(out, "only in first: {name}").expect("a String takes all");
            continue;
        };
        let mut found = String::new();
        if tensor.kind != other.kind && within.is_none() {
            let (first, second) = (tensor.kind.name(), other.kind.name());
            found.push_str(&format!(" type={first}/{second}"));
        }
        if tensor.shape != other.shape {
            let (first, second) = (shape_text(&tensor.shape), shape_text(&other.shape));
            found.push_str(&format!(" shape={first}/{second}"));
        } else {
            let limit = within.unwrap_or(0.0);
            let differences =
                compare_numbers((&first, &second), (tensor, other), limit, &mut buffers)?;
            if differences.count > 0 {
                let worst = short(differences.worst);
                found.push_str(&format!(" differ={} worst={worst}", differences.count));
            }
        }
        if found.is_empty() {
            same += 1;
        } else {
            different += 1;
            writeln!(out, "{name}{found}").expect("a String takes all");
        }
    }
    for tensor in &second.tensors {
        if !known.contains_key(tensor.name.as_str()) {
            only_second += 1;
            writeln!(out, "only in second: {}", tensor.name).expect("a String takes all");
        }
    }
    let keys = compare_keys(&first, &second);
    keys.iter().for_each(|line| out.push_str(line));
    writeln!(
        out,
        "same={same} different={different} only_first={only_first} only_second={only_second} keys={}",
        keys.len()
    )
    .expect("a String takes all");
    Ok(out)
}

fn by_name(model: &Model) -> HashMap<&str, &Tensor> {
    let tensors = model.tensors.iter();
    tensors
        .map(|tensor| (tensor.name.as_str(), tensor))
        .collect()
}

fn compare_keys(first: &Model, second: &Model) -> Vec<String> {
    let values = |model: &'_ Model| -> HashMap<String, Value> {
        model.metadata.keys.iter().cloned().collect()
    };
    let (known, others) = (values(first), values(second));
    let mut lines = Vec::new();
    for (key, value) in &first.metadata.keys {
        match others.get(key) {
            None => lines.push(format!("key only in first: {key}\n")),
            Some(other) if other != value => lines.push(format!("key differs: {key}\n")),
            Some(_) => {}
        }
    }
    for (key, _) in &second.metadata.keys {
        if !known.contains_key(key) {
            lines.push(format!("key only in second: {key}\n"));
        }
    }
    lines
}
