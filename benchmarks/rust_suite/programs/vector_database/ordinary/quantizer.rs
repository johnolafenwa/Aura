//! Vectors with components of one byte.

use crate::math::rounded_div;
use crate::points::{Metric, Near, Points};

pub struct Quantizer {
    pub scale: u32,
    dim: usize,
    /// The codes of all slots, one vector after the other.
    codes: Vec<i8>,
}

impl Quantizer {
    /// Takes the scale from the live points.
    pub fn build(points: &Points) -> Quantizer {
        let largest = points
            .live_slots()
            .flat_map(|slot| points.vector(slot))
            .map(|x| x.unsigned_abs())
            .max()
            .unwrap_or(0);
        Quantizer::with_scale(points, largest.max(1))
    }

    pub fn with_scale(points: &Points, scale: u32) -> Quantizer {
        let mut quantizer = Quantizer {
            scale,
            dim: points.dim,
            codes: Vec::new(),
        };
        quantizer.codes = quantizer.encode(&points.components);
        quantizer
    }

    pub fn encode(&self, vector: &[i32]) -> Vec<i8> {
        let scale = i64::from(self.scale);
        vector
            .iter()
            .map(|x| rounded_div(i64::from(*x) * 127, scale).clamp(-127, 127) as i8)
            .collect()
    }

    /// Adds the point of the next slot.
    pub fn add(&mut self, vector: &[i32]) {
        let codes = self.encode(vector);
        self.codes.extend_from_slice(&codes);
    }

    /// The point with its code key.
    pub fn near(&self, points: &Points, query: &[i8], slot: u32) -> Near {
        let start = slot as usize * self.dim;
        let key = code_key(points.metric, query, &self.codes[start..start + self.dim]);
        Near {
            key,
            id: points.ids[slot as usize],
            slot,
        }
    }
}

fn code_key(metric: Metric, a: &[i8], b: &[i8]) -> i64 {
    let pairs = a.iter().zip(b).map(|(x, y)| (i32::from(*x), i32::from(*y)));
    i64::from(match metric {
        Metric::L2 => pairs.map(|(x, y)| (x - y).pow(2)).sum::<i32>(),
        Metric::Dot | Metric::Cosine => -pairs.map(|(x, y)| x * y).sum::<i32>(),
    })
}
