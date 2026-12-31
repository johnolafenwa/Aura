//! Metrics, the order of points by distance, and the slots of a collection.

use multiversion::multiversion;

use crate::error::{ensure, Fault, Result};
use crate::mask::Mask;
use crate::math::{rounded_div, Fixed};
use crate::rows::{Rows, Space};
use crate::simd::{with_kernel, Kernel};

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

    /// Turns components in thousandths into the stored form.
    pub fn store(self, vector: &mut [i32]) -> Result<()> {
        if self != Metric::Cosine {
            return Ok(());
        }
        let squares: u64 = vector.iter().map(|x| i64::from(*x).pow(2) as u64).sum();
        ensure(squares > 0, Fault::ZeroVector)?;
        divide_rounded(vector, 64_000_000, (4096 * squares).isqrt() as i64);
        Ok(())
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

/// Replaces each number `x` by `x * factor / divisor`, rounded, which fits
/// 32 bits.
///
/// The products are exact in 64-bit floats and the divisors at most 3 * 10^9.
/// So a quotient that is not halfway between two integers is at least
/// 1 / (6 * 10^9) away from there. Below 2^20 the two roundings of the floats
/// are together off by at most 2^-33, which is less.
#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
pub fn divide_rounded(numbers: &mut [i32], factor: i64, divisor: i64) {
    let (factor, divisor) = (factor as f64, divisor as f64);
    for x in numbers {
        let size = f64::from(x.abs()) * factor / divisor + 0.5;
        // SAFETY: the size is not negative and fits.
        let size = unsafe { size.to_int_unchecked::<i32>() };
        *x = if *x < 0 { -size } else { size };
    }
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
    pub ids: Vec<i64>,
    pub live: Mask,
    pub rows: Rows,
}

impl Points {
    pub fn new(metric: Metric, dim: usize) -> Points {
        Points {
            ids: Vec::new(),
            live: Mask::default(),
            rows: Rows::new(metric, dim),
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn push(&mut self, id: i64, vector: &[i32]) -> u32 {
        self.ids.push(id);
        self.live.push(true);
        self.rows.push(vector);
        self.ids.len() as u32 - 1
    }
}

/// Collects the closest of many points.
pub struct Nearest {
    limit: usize,
    /// The largest key that can still belong to the closest.
    pub bound: i64,
    points: Vec<Near>,
}

impl Nearest {
    pub fn new(limit: usize) -> Nearest {
        Nearest {
            limit,
            bound: i64::MAX,
            points: Vec::new(),
        }
    }

    #[inline(always)]
    pub fn offer(&mut self, key: i64, slot: u32, ids: &[i64]) {
        if key <= self.bound {
            self.points.push(Near {
                key,
                id: ids[slot as usize],
                slot,
            });
            if self.points.len() >= 2 * self.limit + 32 {
                self.shrink();
            }
        }
    }

    #[inline(never)]
    fn shrink(&mut self) {
        let (_, last, _) = self.points.select_nth_unstable(self.limit - 1);
        self.bound = last.key;
        self.points.truncate(self.limit);
    }

    /// The closest first.
    pub fn into_sorted(mut self) -> Vec<Near> {
        if self.points.len() > self.limit {
            self.shrink();
        }
        self.points.sort_unstable();
        self.points
    }
}

/// Offers the slots of a set.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512dq+avx512vl+bmi1+bmi2+popcnt",
    "x86_64+avx2+bmi1+bmi2+popcnt"
))]
pub fn offer_mask<S: Space>(space: S, slots: &Mask, ids: &[i64], nearest: &mut Nearest) {
    with_kernel!(K => mask_with::<K, S>(space, slots, ids, nearest))
}

#[inline(always)]
fn mask_with<K: Kernel, S: Space>(space: S, slots: &Mask, ids: &[i64], nearest: &mut Nearest) {
    for (i, word) in slots.words.iter().enumerate() {
        let mut word = *word;
        while word != 0 {
            let slot = i as u32 * 64 + word.trailing_zeros();
            word &= word - 1;
            if let Some(key) = space.key_within::<K>(slot, nearest.bound) {
                nearest.offer(key, slot, ids);
            }
        }
    }
}

/// Offers the slots of a list.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512dq+avx512vl+bmi1+bmi2+popcnt",
    "x86_64+avx2+bmi1+bmi2+popcnt"
))]
pub fn offer_list<S: Space>(space: S, slots: &[u32], ids: &[i64], nearest: &mut Nearest) {
    with_kernel!(K => list_with::<K, S>(space, slots, ids, nearest))
}

#[inline(always)]
fn list_with<K: Kernel, S: Space>(space: S, slots: &[u32], ids: &[i64], nearest: &mut Nearest) {
    for (i, slot) in slots.iter().enumerate() {
        if let Some(ahead) = slots.get(i + 8) {
            space.prefetch(*ahead);
        }
        if let Some(key) = space.key_within::<K>(*slot, nearest.bound) {
            nearest.offer(key, *slot, ids);
        }
    }
}
