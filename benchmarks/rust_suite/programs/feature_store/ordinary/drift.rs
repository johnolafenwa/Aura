//! Compares the values of a training set with the values that were served.

use crate::colfile::ColumnFile;
use crate::column::{Column, Data};
use crate::error::{Error, Result};
use crate::state;
use crate::store::{file_path, Store};
use crate::value::{self, Type};
use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;

const MOST_FREQUENT: usize = 20;

/// The difference of two sets of values.
struct Difference {
    psi: Option<i64>,
    /// For numbers only.
    ks: Option<i64>,
}

fn real_or_dash(real: Option<i64>) -> String {
    real.map_or("-".to_string(), |real| value::number_text(real, Type::Real))
}

/// The sum of `(q - p) * ln(q / p)` over the bins, where `p` and `q` are the shares
/// of the bin in training and in serving.
fn stability_index(training: &[usize], serving: &[usize]) -> Option<i64> {
    let bins = training.len() as f64;
    let n = training.iter().sum::<usize>() as f64;
    let m = serving.iter().sum::<usize>() as f64;
    let mut index = 0.0;
    for (&a, &b) in training.iter().zip(serving) {
        let p = (a as f64 + 0.5) / (n + 0.5 * bins);
        let q = (b as f64 + 0.5) / (m + 0.5 * bins);
        index += (q - p) * (q / p).ln();
    }
    value::real_of(index)
}

fn compare_numbers(mut training: Vec<i64>, mut serving: Vec<i64>) -> Difference {
    training.sort_unstable();
    serving.sort_unstable();
    let (n, m) = (training.len(), serving.len());
    let mut edges: Vec<i64> = (1..=9)
        .map(|i| training[(i * n).div_ceil(10) - 1])
        .collect();
    edges.dedup();
    // The places where the bins end cut the sorted values into the bins.
    let count_bins = |values: &[i64]| {
        let mut start = 0;
        let mut counts = Vec::new();
        for &edge in &edges {
            let end = values.partition_point(|&value| value <= edge);
            counts.push(end - start);
            start = end;
        }
        counts.push(values.len() - start);
        counts
    };
    let psi = stability_index(&count_bins(&training), &count_bins(&serving));

    // `a` and `b` are the numbers of values up to the one that the loop is at.
    let (mut a, mut b, mut largest) = (0, 0, 0);
    while a < n && b < m {
        let value = training[a].min(serving[b]);
        while a < n && training[a] == value {
            a += 1;
        }
        while b < m && serving[b] == value {
            b += 1;
        }
        largest = largest.max((a * m).abs_diff(b * n));
    }
    Difference {
        psi,
        ks: value::real_of(largest as f64 / (n * m) as f64),
    }
}

fn compare_categories<T: Ord + Hash>(training: &[T], serving: &[T]) -> Difference {
    let mut counts: HashMap<&T, usize> = HashMap::new();
    for value in training {
        *counts.entry(value).or_default() += 1;
    }
    let mut frequent: Vec<(&T, usize)> = counts.into_iter().collect();
    frequent.sort_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then_with(|| a.cmp(b)));
    frequent.truncate(MOST_FREQUENT);
    let bins: HashMap<&T, usize> = frequent
        .iter()
        .enumerate()
        .map(|(bin, &(value, _))| (value, bin))
        .collect();
    let count_bins = |values: &[T]| {
        let mut counts = vec![0; frequent.len() + 1];
        for value in values {
            counts[bins.get(value).copied().unwrap_or(frequent.len())] += 1;
        }
        counts
    };
    Difference {
        psi: stability_index(&count_bins(training), &count_bins(serving)),
        ks: None,
    }
}

/// The values that are not null.
fn present<T: Clone>(values: &[T], valid: &[bool]) -> Vec<T> {
    let pairs = values.iter().zip(valid);
    pairs
        .filter(|&(_, &valid)| valid)
        .map(|(value, _)| value.clone())
        .collect()
}

fn mean(numbers: &[i64], kind: Type) -> Option<i64> {
    if numbers.is_empty() {
        return None;
    }
    let sum: i128 = numbers.iter().map(|&number| i128::from(number)).sum();
    let unit = match kind {
        Type::Dec => 10_000.0,
        Type::Real => 1e6,
        _ => 1.0,
    };
    value::real_of(sum as f64 / numbers.len() as f64 / unit)
}

fn compare(name: &str, training: &Column, serving: &Column) -> String {
    let count = |column: &Column| column.valid.iter().filter(|&&valid| valid).count();
    let (n, m) = (count(training), count(serving));
    let null_share = |column: &Column, count: usize| match column.len() {
        0 => Some(0),
        rows => value::real_of((rows - count) as f64 / rows as f64),
    };
    let mut means = (None, None);
    let mut difference = Difference {
        psi: None,
        ks: None,
    };
    match (&training.data, &serving.data) {
        (Data::Numbers(a), Data::Numbers(b)) => {
            let a = present(a, &training.valid);
            let b = present(b, &serving.valid);
            let is_number = training.kind.is_number();
            if is_number {
                means = (mean(&a, training.kind), mean(&b, training.kind));
            }
            if n > 0 && m > 0 {
                difference = match is_number {
                    true => compare_numbers(a, b),
                    false => compare_categories(&a, &b),
                };
            }
        }
        (Data::Texts(a), Data::Texts(b)) => {
            if n > 0 && m > 0 {
                let a = present(a, &training.valid);
                let b = present(b, &serving.valid);
                difference = compare_categories(&a, &b);
            }
        }
        _ => panic!("columns of different types"),
    }
    let status = match difference.psi {
        None => "empty",
        Some(..100_000) => "ok",
        Some(..250_000) => "warn",
        Some(_) => "drift",
    };
    format!(
        "{name} train={n} served={m} null_train={} null_served={} mean_train={} mean_served={} psi={} ks={} status={status}",
        real_or_dash(null_share(training, n)),
        real_or_dash(null_share(serving, m)),
        real_or_dash(means.0),
        real_or_dash(means.1),
        real_or_dash(difference.psi),
        real_or_dash(difference.ks),
    )
}

/// `drift <service> "<name>"`, with a line for each output of the service.
pub fn drift(store: &Store, directory: &Path, service: &str, name: &str) -> Result<Vec<String>> {
    let registry = &store.state.registry;
    let place = registry.find_service(service).ok_or(Error::Unknown)?;
    let service = &registry.services[place];
    let training = ColumnFile::open(&file_path(directory, &format!("{name}.col")))?;

    let mut served_schema = vec![("time".to_string(), Type::Time)];
    served_schema.extend(service.schema.iter().cloned());
    let mut served = Vec::new();
    for file in &store.state.services[place] {
        let file = store.open_table(&state::served_path(file))?;
        if file.schema == served_schema {
            served.push(file);
        }
    }
    if served.iter().all(|file| file.rows() == 0) {
        return Err(Error::Empty);
    }

    let mut lines = Vec::new();
    for (place, (name, kind)) in service.schema.iter().enumerate() {
        let known = training.schema.iter().rposition(|(known, _)| known == name);
        let known = known.ok_or(Error::Unknown)?;
        if training.schema[known].1 != *kind {
            return Err(Error::Type);
        }
        let mut serving = Column::new(*kind);
        for file in &served {
            serving.append(file.read_column(place + 1)?);
        }
        lines.push(compare(name, &training.read_column(known)?, &serving));
    }
    Ok(lines)
}
