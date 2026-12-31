//! Vectors, metrics and the order of points by distance.

use crate::error::{ensure, Fault, Result};
use crate::math::{rounded_div, Fixed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    L2,
    Dot,
    Cosine,
}

impl Metric {
    pub fn from_name(name: &str) -> Option<Metric> {
        Some(match name {
            "l2" => Metric::L2,
            "dot" => Metric::Dot,
            "cosine" => Metric::Cosine,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Metric::L2 => "l2",
            Metric::Dot => "dot",
            Metric::Cosine => "cosine",
        }
    }

    pub fn code(self) -> u8 {
        self as u8 + 1
    }

    pub fn from_code(code: u8) -> Option<Metric> {
        [Metric::L2, Metric::Dot, Metric::Cosine]
            .into_iter()
            .find(|metric| metric.code() == code)
    }

    /// Digits after the point of a stored component.
    pub fn places(self) -> usize {
        if self == Metric::Cosine {
            6
        } else {
            3
        }
    }

    /// The vector that is stored for components in thousandths.
    pub fn stored(self, counts: &[i32]) -> Result<Vec<i32>> {
        if self != Metric::Cosine {
            return Ok(counts.to_vec());
        }
        let squares: u64 = counts.iter().map(|x| i64::from(*x).pow(2) as u64).sum();
        ensure(squares > 0, Fault::ZeroVector)?;
        let root = (4096 * squares).isqrt() as i64;
        Ok(counts
            .iter()
            .map(|x| rounded_div(i64::from(*x) * 64_000_000, root) as i32)
            .collect())
    }

    /// The key that ranks two vectors. Smaller is closer.
    pub fn key(self, a: &[i32], b: &[i32]) -> i64 {
        match self {
            Metric::L2 => squared_distance(a, b),
            Metric::Dot | Metric::Cosine => -a
                .iter()
                .zip(b)
                .map(|(x, y)| i64::from(*x) * i64::from(*y))
                .sum::<i64>(),
        }
    }

    pub fn score(self, key: i64) -> Fixed {
        match self {
            Metric::L2 => Fixed {
                value: key.isqrt(),
                places: 3,
            },
            Metric::Dot => Fixed {
                value: -key,
                places: 6,
            },
            Metric::Cosine => Fixed {
                value: rounded_div(-key, 1_000_000),
                places: 6,
            },
        }
    }
}

pub fn squared_distance(a: &[i32], b: &[i32]) -> i64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (i64::from(*x) - i64::from(*y)).pow(2))
        .sum()
}

/// A point found by a search. The order of the fields is the order of points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Near {
    pub key: i64,
    pub id: i64,
    pub slot: u32,
}

/// The id, the vector and the state of every slot.
pub struct Points {
    pub metric: Metric,
    pub dim: usize,
    pub ids: Vec<i64>,
    pub live: Vec<bool>,
    /// The components of all slots, one vector after the other.
    pub components: Vec<i32>,
}

impl Points {
    pub fn new(metric: Metric, dim: usize) -> Points {
        Points {
            metric,
            dim,
            ids: Vec::new(),
            live: Vec::new(),
            components: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn vector(&self, slot: u32) -> &[i32] {
        let start = slot as usize * self.dim;
        &self.components[start..start + self.dim]
    }

    pub fn push(&mut self, id: i64, vector: &[i32]) -> u32 {
        self.ids.push(id);
        self.live.push(true);
        self.components.extend_from_slice(vector);
        self.ids.len() as u32 - 1
    }

    pub fn is_live(&self, slot: u32) -> bool {
        self.live[slot as usize]
    }

    /// The live slots in ascending order.
    pub fn live_slots(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.len() as u32).filter(|slot| self.is_live(*slot))
    }

    pub fn near(&self, query: &[i32], slot: u32) -> Near {
        let key = self.metric.key(query, self.vector(slot));
        Near {
            key,
            id: self.ids[slot as usize],
            slot,
        }
    }
}
