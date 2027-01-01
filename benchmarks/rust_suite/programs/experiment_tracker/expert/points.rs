//! Points of a metric and what is known about them without reading them.

use crate::simd::{self, fast};

/// The value of a point that is `nan`.
pub const NAN: i64 = i64::MIN;

/// The steps and the values of points, in two columns of one length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Points {
    pub steps: Vec<u64>,
    pub values: Vec<i64>,
}

impl Points {
    pub fn one(step: u64, value: Option<i64>) -> Points {
        Points {
            steps: vec![step],
            values: vec![value.unwrap_or(NAN)],
        }
    }

    pub fn with_capacity(size: usize) -> Points {
        Points {
            steps: Vec::with_capacity(size),
            values: Vec::with_capacity(size),
        }
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn push(&mut self, step: u64, value: i64) {
        self.steps.push(step);
        self.values.push(value);
    }

    pub fn append(&mut self, steps: &[u64], values: &[i64]) {
        self.steps.extend_from_slice(steps);
        self.values.extend_from_slice(values);
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, i64)> + '_ {
        self.steps.iter().copied().zip(self.values.iter().copied())
    }

    pub fn clear(&mut self) {
        self.steps.clear();
        self.values.clear();
    }

    /// Takes out the points from `start` on that are `nan`.
    pub fn remove_nans(&mut self, start: usize) {
        let mut kept = start;
        for i in start..self.len() {
            if self.values[i] != NAN {
                self.steps[kept] = self.steps[i];
                self.values[kept] = self.values[i];
                kept += 1;
            }
        }
        self.steps.truncate(kept);
        self.values.truncate(kept);
    }
}

/// What is known about the values that are not `nan`, in units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValueSummary {
    pub first_step: u64,
    pub last_step: u64,
    pub first: i64,
    pub last: i64,
    pub min: i64,
    pub max: i64,
    pub sum: i128,
}

/// What is known about points, of which there is at least one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub points: u64,
    pub nans: u64,
    pub first_step: u64,
    pub last_step: u64,
    pub values: Option<ValueSummary>,
}

fast! {
    fn summarize(steps: &[u64], values: &[i64]) -> Summary {
        Summary::from_columns(steps, values)
    }
}

impl Summary {
    pub fn of(steps: &[u64], values: &[i64]) -> Summary {
        summarize(steps, values)
    }

    #[inline(always)]
    fn from_columns(steps: &[u64], values: &[i64]) -> Summary {
        let mut summary = Summary {
            points: steps.len() as u64,
            nans: 0,
            first_step: steps[0],
            last_step: steps[steps.len() - 1],
            values: None,
        };
        let (min, max) = simd::limits(values);
        if min == NAN {
            summary.add_with_nans(steps, values);
            return summary;
        }
        let largest = min.unsigned_abs().max(max.unsigned_abs());
        let fits = largest.saturating_mul(values.len() as u64) <= i64::MAX as u64;
        let sum = if fits {
            i128::from(simd::sum(values))
        } else {
            values.iter().map(|v| i128::from(*v)).sum()
        };
        summary.values = Some(ValueSummary {
            first_step: summary.first_step,
            last_step: summary.last_step,
            first: values[0],
            last: values[values.len() - 1],
            min,
            max,
            sum,
        });
        summary
    }

    fn add_with_nans(&mut self, steps: &[u64], values: &[i64]) {
        for (step, value) in steps.iter().copied().zip(values.iter().copied()) {
            if value == NAN {
                self.nans += 1;
                continue;
            }
            match &mut self.values {
                Some(known) => {
                    known.last_step = step;
                    known.last = value;
                    known.min = known.min.min(value);
                    known.max = known.max.max(value);
                    known.sum += i128::from(value);
                }
                None => {
                    self.values = Some(ValueSummary {
                        first_step: step,
                        last_step: step,
                        first: value,
                        last: value,
                        min: value,
                        max: value,
                        sum: i128::from(value),
                    });
                }
            }
        }
    }

    /// Adds what is known about points that come later.
    pub fn extend(&mut self, later: &Summary) {
        self.points += later.points;
        self.nans += later.nans;
        self.last_step = later.last_step;
        match (&mut self.values, &later.values) {
            (Some(known), Some(new)) => {
                known.last_step = new.last_step;
                known.last = new.last;
                known.min = known.min.min(new.min);
                known.max = known.max.max(new.max);
                known.sum += new.sum;
            }
            (known @ None, new) => *known = *new,
            (Some(_), None) => {}
        }
    }
}
