//! Compares the values of a training set with the values that were served.

use crate::colfile::ColumnFile;
use crate::column::Column;
use crate::error::{Error, Result};
use crate::keys::Ranks;
use crate::sorting;
use crate::state;
use crate::store::{file_path, Store};
use crate::value::{self, Type};
use std::borrow::Cow;
use std::cmp::Reverse;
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

/// Compares two sets of numbers, neither of which is empty.
fn compare_numbers(training: &[i64], serving: &[i64]) -> Difference {
    let (n, m) = (training.len(), serving.len());
    // All numbers in order, doubled, and those that were served with 1 added.
    let doubled = training.iter().map(|&number| number * 2);
    let mut all: Vec<i64> = doubled
        .chain(serving.iter().map(|&number| number * 2 + 1))
        .collect();
    sorting::sort_numbers(&mut all);

    let mut sorted_training = vec![0; n + 1];
    let mut sorted_serving = vec![0; m + 1];
    // `a` and `b` are the numbers of values up to the one that the loop is at.
    let (mut a, mut b, mut largest) = (0, 0, 0);
    let after = all[1..].iter().map(|number| number >> 1);
    for (&number, next) in all.iter().zip(after.chain([i64::MAX])) {
        let (value, is_served) = (number >> 1, (number & 1) as usize);
        sorted_training[a] = value;
        sorted_serving[b] = value;
        a += 1 - is_served;
        b += is_served;
        // Only the last one of equal values counts.
        let difference = (a * m).abs_diff(b * n);
        largest = largest.max(if value == next { 0 } else { difference });
    }
    sorted_training.truncate(n);
    sorted_serving.truncate(m);

    let edges = (1..=9).map(|i| sorted_training[(i * n).div_ceil(10) - 1]);
    let mut edges: Vec<i64> = edges.collect();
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
    Difference {
        psi: stability_index(&count_bins(&sorted_training), &count_bins(&sorted_serving)),
        ks: value::real_of(largest as f64 / (n * m) as f64),
    }
}

/// Compares two sets of texts, by their numbers, or of truth values.
fn compare_categories(training: &[i64], serving: &[i64], kind: Type) -> Difference {
    let ranks = Ranks::new(training, kind);
    let mut counts = vec![0usize; ranks.keys.len()];
    for &value in training {
        counts[ranks.rank(value) as usize] += 1;
    }
    let mut frequent: Vec<usize> = (0..counts.len()).collect();
    frequent.sort_by_key(|&rank| (Reverse(counts[rank]), rank));
    frequent.truncate(MOST_FREQUENT);
    let mut bins = vec![frequent.len(); counts.len()];
    for (bin, &rank) in frequent.iter().enumerate() {
        bins[rank] = bin;
    }
    let count_bins = |values: &[i64]| {
        let mut counts = vec![0; frequent.len() + 1];
        for &value in values {
            counts[ranks.find(value).map_or(frequent.len(), |rank| bins[rank])] += 1;
        }
        counts
    };
    Difference {
        psi: stability_index(&count_bins(training), &count_bins(serving)),
        ks: None,
    }
}

/// The values that are not null.
fn present(column: &Column) -> Cow<'_, [i64]> {
    match &column.valid {
        None => Cow::Borrowed(&column.numbers),
        Some(valid) => {
            let pairs = column.numbers.iter().zip(valid);
            let values = pairs.filter(|&(_, &valid)| valid);
            values.map(|(&number, _)| number).collect()
        }
    }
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
    let (a, b) = (present(training), present(serving));
    let (n, m) = (a.len(), b.len());
    let null_share = |column: &Column, count: usize| match column.len() {
        0 => Some(0),
        rows => value::real_of((rows - count) as f64 / rows as f64),
    };
    let is_number = training.kind.is_number();
    let means = match is_number {
        true => (mean(&a, training.kind), mean(&b, training.kind)),
        false => (None, None),
    };
    let difference = match is_number {
        _ if n == 0 || m == 0 => Difference {
            psi: None,
            ks: None,
        },
        true => compare_numbers(&a, &b),
        false => compare_categories(&a, &b, training.kind),
    };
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
            file.read_column(place + 1, &mut serving)?;
        }
        let mut trained = Column::new(*kind);
        training.read_column(known, &mut trained)?;
        lines.push(compare(name, &trained, &serving));
    }
    Ok(lines)
}
