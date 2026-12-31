//! The commands `list`, `keys` and `stats`.

use crate::convert::PIECE;
use crate::error::{self, Result};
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

/// What the numbers of a tensor have been so far.
struct Statistics {
    smallest: f64,
    largest: f64,
    sum: f64,
    count: u64,
    finite: u64,
    zeros: u64,
}

impl Statistics {
    fn new() -> Statistics {
        Statistics {
            smallest: f64::INFINITY,
            largest: f64::NEG_INFINITY,
            sum: 0.0,
            count: 0,
            finite: 0,
            zeros: 0,
        }
    }

    fn add(&mut self, numbers: &[f32]) {
        self.count += numbers.len() as u64;
        for &number in numbers {
            if !number.is_finite() {
                continue;
            }
            let number = f64::from(number);
            self.finite += 1;
            self.zeros += u64::from(number == 0.0);
            self.smallest = self.smallest.min(number);
            self.largest = self.largest.max(number);
            self.sum += number;
        }
    }

    fn show(&self) -> String {
        let (smallest, largest, mean) = if self.finite == 0 {
            ("-".to_owned(), "-".to_owned(), "-".to_owned())
        } else {
            let mean = self.sum / self.finite as f64;
            (short(self.smallest), short(self.largest), short(mean))
        };
        let share = if self.count == 0 {
            0.0
        } else {
            self.zeros as f64 / self.count as f64
        };
        let nonfinite = self.count - self.finite;
        format!("min={smallest} max={largest} mean={mean} zeros={share:.4} nonfinite={nonfinite}")
    }
}

/// How far numbers are from their references.
#[derive(Default)]
struct Distance {
    pairs: u64,
    squares: f64,
    signal: f64,
    worst: f64,
}

impl Distance {
    fn add(&mut self, numbers: &[f32], references: &[f32]) {
        for (&number, &reference) in numbers.iter().zip(references) {
            if !(number.is_finite() && reference.is_finite()) {
                continue;
            }
            let reference = f64::from(reference);
            let distance = f64::from(number) - reference;
            self.pairs += 1;
            self.squares += distance * distance;
            self.signal += reference * reference;
            self.worst = self.worst.max(distance.abs());
        }
    }

    fn merge(&mut self, other: &Distance) {
        self.pairs += other.pairs;
        self.squares += other.squares;
        self.signal += other.signal;
        self.worst = self.worst.max(other.worst);
    }

    fn show(&self) -> String {
        if self.pairs == 0 {
            return " rmse=- worst=- snr=-".to_owned();
        }
        let ratio = if self.squares == 0.0 {
            "exact".to_owned()
        } else if self.signal == 0.0 {
            "-".to_owned()
        } else {
            format!("{:.2}", 10.0 * (self.signal / self.squares).log10())
        };
        let rmse = (self.squares / self.pairs as f64).sqrt();
        format!(
            " rmse={} worst={} snr={ratio}",
            short(rmse),
            short(self.worst)
        )
    }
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
        let mut statistics = Statistics::new();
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
        write!(out, "{} {kind} {shape} {}", tensor.name, statistics.show())
            .expect("a String takes all");
        if other.is_some() {
            out.push_str(&distance.show());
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
        out.push_str(&total_distance.show());
    }
    out.push('\n');
    Ok(out)
}
