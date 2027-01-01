//! Points of a metric and what is known about them without reading them.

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

    pub fn append(&mut self, other: &Points) {
        self.steps.extend_from_slice(&other.steps);
        self.values.extend_from_slice(&other.values);
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, i64)> + '_ {
        self.steps.iter().copied().zip(self.values.iter().copied())
    }

    /// Cuts the points into pieces of at most `size`.
    pub fn pieces(&self, size: usize) -> impl Iterator<Item = (&[u64], &[i64])> {
        self.steps.chunks(size).zip(self.values.chunks(size))
    }

    /// Takes out the points that are `nan`.
    pub fn remove_nans(&mut self) {
        if self.values.contains(&NAN) {
            let (steps, values) = self.iter().filter(|point| point.1 != NAN).unzip();
            *self = Points { steps, values };
        }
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

impl Summary {
    pub fn of(steps: &[u64], values: &[i64]) -> Summary {
        let mut summary = Summary {
            points: steps.len() as u64,
            nans: 0,
            first_step: steps[0],
            last_step: steps[steps.len() - 1],
            values: None,
        };
        for (step, value) in steps.iter().copied().zip(values.iter().copied()) {
            if value == NAN {
                summary.nans += 1;
                continue;
            }
            match &mut summary.values {
                Some(known) => {
                    known.last_step = step;
                    known.last = value;
                    known.min = known.min.min(value);
                    known.max = known.max.max(value);
                    known.sum += i128::from(value);
                }
                None => {
                    summary.values = Some(ValueSummary {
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
        summary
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
