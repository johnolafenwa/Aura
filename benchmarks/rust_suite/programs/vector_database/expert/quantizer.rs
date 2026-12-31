//! Vectors with components of one byte.

use multiversion::multiversion;

use crate::mask::Mask;
use crate::points::{divide_rounded, Metric, Nearest};
use crate::rows::Rows;
use crate::simd::{with_kernel, Bytes, Kernel, Narrow};

pub struct Quantizer {
    pub scale: u32,
    lanes: usize,
    /// The codes of all slots, each filled up with zeros to whole lanes.
    codes: Vec<Bytes>,
}

impl Quantizer {
    /// Takes the scale from the live rows.
    pub fn build(rows: &Rows, live: &Mask) -> Quantizer {
        let mut row = Vec::new();
        let mut largest = 1;
        for slot in live.iter() {
            row.clear();
            rows.extend_row(slot, &mut row);
            largest = row.iter().fold(largest, |most, x| most.max(x.abs()));
        }
        Quantizer::with_scale(rows, live.len(), largest as u32)
    }

    pub fn with_scale(rows: &Rows, slots: usize, scale: u32) -> Quantizer {
        let lanes = rows.dim.div_ceil(32);
        let mut quantizer = Quantizer {
            scale,
            lanes,
            codes: Vec::with_capacity(slots * lanes),
        };
        let mut row = Vec::new();
        for slot in 0..slots as u32 {
            row.clear();
            rows.extend_row(slot, &mut row);
            quantizer.add(&mut row);
        }
        quantizer
    }

    /// Turns a vector into its codes.
    fn encode(&self, vector: &mut [i32]) {
        divide_rounded(vector, 127, i64::from(self.scale));
        vector
            .iter_mut()
            .for_each(|code| *code = (*code).clamp(-127, 127));
    }

    /// Adds the point of the next slot. Its vector is used up.
    pub fn add(&mut self, vector: &mut [i32]) {
        self.encode(vector);
        for part in vector.chunks(32) {
            let mut lane = Bytes([0; 32]);
            for (to, from) in lane.0.iter_mut().zip(part) {
                *to = *from as i8;
            }
            self.codes.push(lane);
        }
    }

    /// The `limit` slots that are closest to a vector by codes.
    pub fn closest(
        &self,
        metric: Metric,
        vector: &[i32],
        slots: Slots,
        ids: &[i64],
        limit: usize,
    ) -> Vec<u32> {
        let mut query = vector.to_vec();
        self.encode(&mut query);
        let query: Vec<Narrow> = query
            .chunks(32)
            .map(|part| {
                let mut lane = Narrow([0; 32]);
                for (to, from) in lane.0.iter_mut().zip(part) {
                    *to = *from as i16;
                }
                lane
            })
            .collect();
        let mut nearest = Nearest::new(limit);
        if metric == Metric::L2 {
            rank::<true>(&self.codes, self.lanes, &query, slots, ids, &mut nearest);
        } else {
            rank::<false>(&self.codes, self.lanes, &query, slots, ids, &mut nearest);
        }
        nearest
            .into_sorted()
            .into_iter()
            .map(|near| near.slot)
            .collect()
    }
}

#[derive(Clone, Copy)]
pub enum Slots<'a> {
    Mask(&'a Mask),
    List(&'a [u32]),
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512dq+avx512vl+bmi1+bmi2+popcnt",
    "x86_64+avx2+bmi1+bmi2+popcnt"
))]
fn rank<const L2: bool>(
    codes: &[Bytes],
    lanes: usize,
    query: &[Narrow],
    slots: Slots,
    ids: &[i64],
    nearest: &mut Nearest,
) {
    with_kernel!(K => rank_with::<K, L2>(codes, lanes, query, slots, ids, nearest))
}

#[inline(always)]
fn rank_with<K: Kernel, const L2: bool>(
    codes: &[Bytes],
    lanes: usize,
    query: &[Narrow],
    slots: Slots,
    ids: &[i64],
    nearest: &mut Nearest,
) {
    let mut offer = |slot: u32| {
        let row = &codes[slot as usize * lanes..][..lanes];
        // SAFETY: a kernel is only used where it can run.
        let key = unsafe {
            if L2 {
                K::bytes_distance(row, query)
            } else {
                -K::bytes_dot(row, query)
            }
        };
        nearest.offer(i64::from(key), slot, ids);
    };
    match slots {
        Slots::Mask(mask) => {
            for (i, word) in mask.words.iter().enumerate() {
                let mut word = *word;
                while word != 0 {
                    offer(i as u32 * 64 + word.trailing_zeros());
                    word &= word - 1;
                }
            }
        }
        Slots::List(list) => list.iter().for_each(|slot| offer(*slot)),
    }
}
