//! The statistics of a metric.

use crate::error::{Fault, Result};
use crate::number::{real, sum_real, whole_value, UNIT};
use crate::points::{Points, Summary};
use crate::simd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Statistic {
    Count,
    Nans,
    First,
    Last,
    Min,
    Max,
    Sum,
    Mean,
    FirstStep,
    LastStep,
    MinStep,
    MaxStep,
    Deviation,
    Median,
    Percentile(u32),
    At(u64),
    Tail(u64),
    Area,
    Slope,
}

impl Statistic {
    /// The statistic that a name without an argument stands for.
    pub fn from_name(name: &str) -> Result<Statistic> {
        Ok(match name {
            "count" => Statistic::Count,
            "nans" => Statistic::Nans,
            "first" => Statistic::First,
            "last" => Statistic::Last,
            "min" => Statistic::Min,
            "max" => Statistic::Max,
            "sum" => Statistic::Sum,
            "mean" => Statistic::Mean,
            "first_step" => Statistic::FirstStep,
            "last_step" => Statistic::LastStep,
            "min_step" => Statistic::MinStep,
            "max_step" => Statistic::MaxStep,
            "std" => Statistic::Deviation,
            "median" => Statistic::Median,
            "area" => Statistic::Area,
            "slope" => Statistic::Slope,
            _ => return percentile(name),
        })
    }

    /// Reads a statistic from the text that the store keeps.
    pub fn from_text(text: &str) -> Result<Statistic> {
        let Some(inner) = text.strip_suffix(')') else {
            return Statistic::from_name(text);
        };
        let (name, digits) = inner.split_once('(').ok_or(Fault::NoField)?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Fault::Syntax);
        }
        Statistic::with_argument(name, whole_value(digits.as_bytes())?)
    }

    pub fn with_argument(name: &str, n: u64) -> Result<Statistic> {
        match name {
            "at" => Ok(Statistic::At(n)),
            "tail" if (1..=UNIT as u64).contains(&n) => Ok(Statistic::Tail(n)),
            "tail" => Err(Fault::Range),
            _ => Err(Fault::NoField),
        }
    }

    /// What is known without the points: nothing if it takes them.
    pub fn in_summary(self, summary: &Summary) -> Option<Option<f64>> {
        let values = summary.values.as_ref();
        Some(match self {
            Statistic::Count => Some((summary.points - summary.nans) as f64),
            Statistic::Nans => Some(summary.nans as f64),
            Statistic::First => values.map(|v| real(v.first)),
            Statistic::Last => values.map(|v| real(v.last)),
            Statistic::Min => values.map(|v| real(v.min)),
            Statistic::Max => values.map(|v| real(v.max)),
            Statistic::Sum => values.map(|v| sum_real(v.sum)),
            Statistic::Mean => {
                values.map(|v| sum_real(v.sum) / (summary.points - summary.nans) as f64)
            }
            Statistic::FirstStep => values.map(|v| v.first_step as f64),
            Statistic::LastStep => values.map(|v| v.last_step as f64),
            _ => return None,
        })
    }

    /// Any other statistic, from points without `nan`. Missing when there are none.
    pub fn in_points(self, points: &Points) -> Option<f64> {
        let (steps, values) = (&points.steps, &points.values);
        let m = values.len();
        if m == 0 {
            return None;
        }
        let mean = || sum_real(total(values)) / m as f64;
        match self {
            Statistic::MinStep => {
                let (min, _) = simd::limits(values);
                values
                    .iter()
                    .position(|v| *v == min)
                    .map(|i| steps[i] as f64)
            }
            Statistic::MaxStep => {
                let (_, max) = simd::limits(values);
                values
                    .iter()
                    .position(|v| *v == max)
                    .map(|i| steps[i] as f64)
            }
            Statistic::Deviation => {
                let mut reals = Vec::new();
                simd::to_reals(values, &mut reals);
                Some(deviation(&reals, mean()))
            }
            Statistic::Median => {
                let mut values = values.clone();
                let (low, middle, _) = values.select_nth_unstable(m / 2);
                let middle = real(*middle);
                if m % 2 == 1 {
                    return Some(middle);
                }
                low.iter().max().map(|below| (real(*below) + middle) / 2.0)
            }
            Statistic::Percentile(n) => {
                let position = (n as usize * m).div_ceil(100).max(1);
                let mut values = values.clone();
                Some(real(*values.select_nth_unstable(position - 1).1))
            }
            Statistic::At(n) => {
                let end = steps.partition_point(|step| *step <= n);
                end.checked_sub(1).map(|i| real(values[i]))
            }
            Statistic::Tail(n) => {
                let size = m.min(n as usize);
                Some(sum_real(total(&values[m - size..])) / size as f64)
            }
            Statistic::Area => {
                let mut area = 0.0;
                for (step, value) in steps.windows(2).zip(values.windows(2)) {
                    let width = (step[1] - step[0]) as f64;
                    area += width * (real(value[0]) + real(value[1])) / 2.0;
                }
                Some(area)
            }
            Statistic::Slope => slope(steps, values, mean()),
            _ => unreachable!("the summary gives this statistic"),
        }
    }
}

fn percentile(name: &str) -> Result<Statistic> {
    let digits = name.strip_prefix('p').ok_or(Fault::NoField)?;
    if !(1..=3).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Fault::NoField);
    }
    match digits.parse() {
        Ok(n) if n <= 100 => Ok(Statistic::Percentile(n)),
        _ => Err(Fault::Range),
    }
}

pub fn total(values: &[i64]) -> i128 {
    values.iter().map(|v| i128::from(*v)).sum()
}

fn slope(steps: &[u64], values: &[i64], mean: f64) -> Option<f64> {
    let sum: u128 = steps.iter().map(|s| u128::from(*s)).sum();
    let middle = sum as f64 / steps.len() as f64;
    let (mut above, mut below) = (0.0, 0.0);
    for (step, value) in steps.iter().zip(values) {
        let distance = *step as f64 - middle;
        above += distance * (real(*value) - mean);
        below += distance * distance;
    }
    (below != 0.0).then(|| above / below)
}

/// The median of sorted values, which are not empty.
pub fn median<T>(sorted: &[T], real: impl Fn(&T) -> f64) -> f64 {
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        real(&sorted[middle])
    } else {
        (real(&sorted[middle - 1]) + real(&sorted[middle])) / 2.0
    }
}

/// The standard deviation of values with this mean.
pub fn deviation(values: &[f64], mean: f64) -> f64 {
    let mut sum = 0.0;
    for x in values {
        sum += (x - mean) * (x - mean);
    }
    (sum / values.len() as f64).sqrt()
}
