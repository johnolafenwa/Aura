//! The commands `list`, `keys` and `stats`.

use crate::convert::PIECE;
use crate::error::{self, Result};
use crate::kernels::{Distance, Statistics};
use crate::kinds::shape_text;
use crate::model::{scientific, Model, Tensor};
use crate::patterns::Pattern;
use std::fmt::Write;
use std::path::Path;

/// The tensors whose names match one of the patterns, or all without patterns.
fn chosen<'a>(model: &'a Model, like: &'a [Pattern]) -> impl Iterator<Item = &'a Tensor> {
    model
        .tensors
        .iter()
        .filter(|tensor| like.is_empty() || like.iter().any(|p| p.is_match(&tensor.name)))
}

pub fn list(folder: &Path, file: &str, like: &[Pattern]) -> Result<String> {
    let model = Model::open(folder, file)?;
    let mut lines = String::new();
    let (mut tensors, mut elements, mut bytes) = (0, 0, 0);
    for tensor in chosen(&model, like) {
        tensors += 1;
        elements += tensor.count();
        bytes += tensor.bytes();
        let kind = tensor.kind.name();
        let shape = shape_text(&tensor.shape);
        writeln!(lines, "{} {kind} {shape} {}", tensor.name, tensor.bytes())
            .expect("a String takes all");
    }
    let format = model.format.name();
    let files = model.files.len();
    Ok(format!(
        "format={format} files={files} tensors={tensors} elements={elements} bytes={bytes}\n{lines}"
    ))
}

pub fn keys(folder: &Path, file: &str) -> Result<String> {
    let model = Model::open(folder, file)?;
    let mut out = format!("keys={}\n", model.metadata.keys.len());
    for (key, value) in &model.metadata.keys {
        writeln!(out, "{key} {}", value.show()).expect("a String takes all");
    }
    Ok(out)
}

/// A number with five digits after the point. A zero has no sign.
pub fn short(number: f64) -> String {
    scientific(if number == 0.0 { 0.0 } else { number }, 5)
}

fn show_statistics(statistics: &Statistics, count: u64) -> String {
    let Statistics {
        smallest,
        largest,
        sum,
        finite,
        zeros,
    } = *statistics;
    let range = if finite == 0 {
        "min=- max=- mean=-".to_owned()
    } else {
        let (smallest, largest) = (short(smallest), short(largest));
        format!(
            "min={smallest} max={largest} mean={}",
            short(sum / finite as f64)
        )
    };
    let share = if count == 0 {
        0.0
    } else {
        zeros as f64 / count as f64
    };
    format!("{range} zeros={share:.4} nonfinite={}", count - finite)
}

fn show_distance(distance: &Distance) -> String {
    let Distance {
        pairs,
        squares,
        signal,
        worst,
    } = *distance;
    if pairs == 0 {
        return " rmse=- worst=- snr=-".to_owned();
    }
    let ratio = if squares == 0.0 {
        "exact".to_owned()
    } else if signal == 0.0 {
        "-".to_owned()
    } else {
        format!("{:.2}", 10.0 * (signal / squares).log10())
    };
    let rmse = (squares / pairs as f64).sqrt();
    format!(" rmse={} worst={} snr={ratio}", short(rmse), short(worst))
}

pub fn stats(folder: &Path, file: &str, like: &[Pattern], against: Option<&str>) -> Result<String> {
    let model = Model::open(folder, file)?;
    let other = against
        .map(|name| Model::open(folder, name).map(|model| (name, model)))
        .transpose()?;
    let mut numbers = vec![0.0; PIECE];
    let mut references = vec![0.0; PIECE];
    let mut total_distance = Distance::default();
    let (mut tensors, mut elements, mut zeros) = (0, 0, 0);
    let mut out = String::new();
    for tensor in chosen(&model, like) {
        model.check_scales(tensor)?;
        let reference = other
            .as_ref()
            .map(|(name, other)| {
                let same = |t: &&Tensor| t.name == tensor.name && t.shape == tensor.shape;
                other.tensors.iter().find(same).ok_or_else(|| {
                    error::plan(name, format!("no tensor {} of this shape", tensor.name))
                })
            })
            .transpose()?;
        let mut statistics = Statistics::default();
        let mut distance = Distance::default();
        let count = tensor.count();
        for start in (0..count).step_by(PIECE) {
            let length = PIECE.min((count - start) as usize);
            let numbers = &mut numbers[..length];
            model.read(tensor, start, numbers);
            statistics.add(numbers);
            if let (Some((_, other)), Some(reference)) = (&other, reference) {
                let references = &mut references[..length];
                other.read(reference, start, references);
                distance.add(numbers, references);
            }
        }
        tensors += 1;
        elements += count;
        zeros += statistics.zeros;
        let kind = tensor.kind.name();
        let shape = shape_text(&tensor.shape);
        write!(
            out,
            "{} {kind} {shape} {}",
            tensor.name,
            show_statistics(&statistics, count)
        )
        .expect("a String takes all");
        if other.is_some() {
            out.push_str(&show_distance(&distance));
            total_distance.merge(&distance);
        }
        out.push('\n');
    }
    write!(
        out,
        "total tensors={tensors} elements={elements} zeros={zeros}"
    )
    .expect("a String takes all");
    if other.is_some() {
        out.push_str(&show_distance(&total_distance));
    }
    out.push('\n');
    Ok(out)
}
