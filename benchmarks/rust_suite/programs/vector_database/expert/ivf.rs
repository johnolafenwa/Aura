//! The IVF index: points in lists around k-means centres.

use multiversion::multiversion;

use crate::mask::Mask;
use crate::math::rounded_div;
use crate::points::Metric;
use crate::rows::{with_space, Rows, Space};
use crate::simd::{with_kernel, Kernel, Narrow, Portable, Wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IvfOptions {
    pub lists: u32,
    pub rounds: u32,
}

impl IvfOptions {
    pub const DEFAULT: IvfOptions = IvfOptions {
        lists: 16,
        rounds: 4,
    };

    pub fn in_range(self) -> bool {
        (1..=65_536).contains(&self.lists) && self.rounds <= 50
    }
}

pub struct Ivf {
    pub options: IvfOptions,
    pub centres: Centres,
    /// The centres as they are compared with queries.
    ranked: Rows,
    /// The live slots around each centre, ascending.
    pub lists: Vec<Vec<u32>>,
    /// The list of each live slot.
    homes: Vec<u32>,
}

impl Ivf {
    pub fn build(options: IvfOptions, rows: &Rows, live: &Mask) -> Ivf {
        let slots: Vec<u32> = live.iter().collect();
        let k = slots.len().min(options.lists as usize);
        let mut components = Vec::with_capacity(k * rows.dim);
        for i in 0..k {
            rows.extend_row(slots[i * slots.len() / k], &mut components);
        }
        let mut centres = Centres::new(rows.dim, components);

        let samples = slots.len().min(64 * k);
        let mut homes = vec![0; rows.len()];
        // The vectors of the sample, one after the other.
        let mut sample = Vec::with_capacity(samples * rows.dim);
        let sample_slots: Vec<u32> = (0..samples)
            .map(|j| slots[j * slots.len() / samples])
            .collect();
        sample_slots
            .iter()
            .for_each(|slot| rows.extend_row(*slot, &mut sample));
        for _ in 0..options.rounds {
            centres = improved(&centres, &sample, &sample_slots, &mut homes);
        }

        let mut lists = vec![Vec::new(); k];
        let mut row = Vec::with_capacity(rows.dim);
        for slot in slots {
            row.clear();
            rows.extend_row(slot, &mut row);
            let home = centres.closest(&row, homes[slot as usize]);
            homes[slot as usize] = home;
            lists[home as usize].push(slot);
        }
        let ranked = centres.rows(rows.metric);
        Ivf {
            options,
            centres,
            ranked,
            lists,
            homes,
        }
    }

    /// An index that was read from a file.
    pub fn from_parts(
        options: IvfOptions,
        rows: &Rows,
        components: Vec<i32>,
        lists: Vec<Vec<u32>>,
    ) -> Ivf {
        let mut homes = vec![0; rows.len()];
        for (number, list) in lists.iter().enumerate() {
            list.iter()
                .for_each(|slot| homes[*slot as usize] = number as u32);
        }
        let centres = Centres::new(rows.dim, components);
        let ranked = centres.rows(rows.metric);
        Ivf {
            options,
            centres,
            ranked,
            lists,
            homes,
        }
    }

    /// Adds the newest slot.
    pub fn add(&mut self, slot: u32, vector: &[i32]) {
        if self.lists.is_empty() {
            self.centres = Centres::new(vector.len(), vector.to_vec());
            self.ranked.push(vector);
            self.lists.push(Vec::new());
        }
        let home = self.centres.closest(vector, 0);
        self.homes.resize(slot as usize, 0);
        self.homes.push(home);
        self.lists[home as usize].push(slot);
    }

    pub fn remove(&mut self, slot: u32) {
        let list = &mut self.lists[self.homes[slot as usize] as usize];
        if let Ok(at) = list.binary_search(&slot) {
            list.remove(at);
        }
    }

    /// The slots of a set in the lists closest to the query, from at least
    /// `probe` lists and until there are `limit`.
    pub fn candidates(&self, vector: &[i32], probe: usize, limit: usize, slots: &Mask) -> Vec<u32> {
        let mut order = self.centres.keys(&self.ranked, vector);
        let mut found = Vec::new();
        let mut read = 0;
        while read < order.len() && (read < probe || found.len() < limit) {
            // Puts the closest of the rest in order, as many as are needed now.
            let rest = &mut order[read..];
            let next = if read < probe { probe - read } else { 8 }.min(rest.len());
            if next < rest.len() {
                rest.select_nth_unstable(next);
            }
            rest[..next].sort_unstable();
            for (_, list) in &rest[..next] {
                if read >= probe && found.len() >= limit {
                    break;
                }
                let list = &self.lists[*list as usize];
                found.extend(list.iter().copied().filter(|slot| slots.contains(*slot)));
                read += 1;
            }
        }
        found
    }
}

/// The means of the vectors of the sample that are closest to each centre.
/// `homes` has the closest centre of each slot in the round before.
fn improved(centres: &Centres, sample: &[i32], slots: &[u32], homes: &mut [u32]) -> Centres {
    let dim = centres.dim;
    let mut components = centres.components.clone();
    let mut sums = vec![0_i64; components.len()];
    let mut counts = vec![0_i64; components.len() / dim];
    for (vector, slot) in sample.chunks_exact(dim).zip(slots) {
        let home = &mut homes[*slot as usize];
        *home = centres.closest(vector, *home);
        counts[*home as usize] += 1;
        for (sum, x) in sums[*home as usize * dim..][..dim].iter_mut().zip(vector) {
            *sum += i64::from(*x);
        }
    }
    let means = components
        .chunks_exact_mut(dim)
        .zip(sums.chunks_exact(dim))
        .zip(counts);
    for ((centre, sums), count) in means.filter(|(_, count)| *count > 0) {
        for (x, sum) in centre.iter_mut().zip(sums) {
            *x = rounded_div(*sum, count) as i32;
        }
    }
    Centres::new(dim, components)
}

/// Centres in one block.
const WIDTH: usize = 16;

/// Vectors to which others are assigned.
pub struct Centres {
    dim: usize,
    /// The components of all centres, one after the other.
    pub components: Vec<i32>,
    /// The same by block, then by pair of components, when all are small.
    blocks: Vec<Narrow>,
    /// The largest component of a vector that can be compared with the blocks.
    small: i32,
}

impl Centres {
    fn new(dim: usize, components: Vec<i32>) -> Centres {
        // As for `Shape::Small`.
        let small = ((i32::MAX / dim as i32).isqrt() / 2).min(16_000);
        let mut blocks = Vec::new();
        if components.iter().all(|x| x.abs() <= small) {
            for block in components.chunks(WIDTH * dim) {
                for pair in 0..dim.div_ceil(2) {
                    let mut lane = Narrow([0; 2 * WIDTH]);
                    for (to, centre) in lane.0.chunks_mut(2).zip(block.chunks_exact(dim)) {
                        for (x, from) in to.iter_mut().zip(&centre[2 * pair..]) {
                            *x = *from as i16;
                        }
                    }
                    blocks.push(lane);
                }
            }
        }
        Centres {
            dim,
            components,
            blocks,
            small,
        }
    }

    fn len(&self) -> usize {
        self.components.len() / self.dim
    }

    /// The pairs of a vector's components, if they are small enough for the
    /// blocks.
    fn pairs(&self, vector: &[i32]) -> Option<Vec<[i16; 2]>> {
        if self.blocks.is_empty() || vector.iter().any(|x| x.abs() > self.small) {
            return None;
        }
        let pair = |pair: &[i32]| [pair[0] as i16, pair.get(1).map_or(0, |x| *x as i16)];
        Some(vector.chunks(2).map(pair).collect())
    }

    /// The centre with the least squared distance, the lowest number in a
    /// tie. There is at least one. `guess` is a centre that may be close.
    fn closest(&self, vector: &[i32], guess: u32) -> u32 {
        if let Some(pairs) = self.pairs(vector) {
            return closest_in_blocks(&self.blocks, &pairs, self.len(), guess);
        }
        let centres = self.components.chunks_exact(self.dim);
        centres
            .map(|centre| squared_distance(centre, vector))
            .enumerate()
            .min_by_key(|(_, distance)| *distance)
            .map_or(0, |(number, _)| number as u32)
    }

    /// The centres as rows. Means of unit vectors are not longer than those.
    fn rows(&self, metric: Metric) -> Rows {
        let mut rows = Rows::new(metric, self.dim);
        self.components
            .chunks_exact(self.dim)
            .for_each(|centre| rows.push(centre));
        rows
    }

    /// The key of each centre and a vector, with its number.
    fn keys(&self, rows: &Rows, vector: &[i32]) -> Vec<(i64, u32)> {
        if rows.metric == Metric::L2 {
            if let Some(pairs) = self.pairs(vector) {
                return keys_in_blocks(&self.blocks, &pairs, self.len());
            }
        }
        let query = rows.query(vector);
        with_space!(rows, &query, space => {
            (0..self.len() as u32).map(|number| (space.key::<Portable>(number), number)).collect()
        })
    }
}

#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn squared_distance(a: &[i32], b: &[i32]) -> i64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| i64::from(x - y) * i64::from(x - y))
        .sum()
}

const NO_SUMS: Wide = Wide([0; WIDTH]);

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512dq+avx512vl", "x86_64+avx2"))]
fn keys_in_blocks(blocks: &[Narrow], vector: &[[i16; 2]], count: usize) -> Vec<(i64, u32)> {
    with_kernel!(K => keys_with::<K>(blocks, vector, count))
}

#[inline(always)]
fn keys_with<K: Kernel>(blocks: &[Narrow], vector: &[[i16; 2]], count: usize) -> Vec<(i64, u32)> {
    let mut keys = Vec::with_capacity(count);
    for block in blocks.chunks_exact(vector.len()) {
        let mut sums = NO_SUMS;
        // SAFETY: a kernel is only used where it can run.
        unsafe { K::add_distances(&mut sums, block, vector) };
        let start = keys.len();
        let numbers = start as u32..count as u32;
        keys.extend(
            sums.0
                .iter()
                .zip(numbers)
                .map(|(sum, number)| (i64::from(*sum), number)),
        );
    }
    keys
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512dq+avx512vl", "x86_64+avx2"))]
fn closest_in_blocks(blocks: &[Narrow], vector: &[[i16; 2]], count: usize, guess: u32) -> u32 {
    with_kernel!(K => closest_with::<K>(blocks, vector, count, guess))
}

#[inline(always)]
fn closest_with<K: Kernel>(
    blocks: &[Narrow],
    vector: &[[i16; 2]],
    count: usize,
    guess: u32,
) -> u32 {
    let height = vector.len();
    let mut best = (i32::MAX, u32::MAX);
    let mut look = |number: usize| {
        let (block, others) = blocks[number * height..][..height].split_at(height / 2);
        let (vector, other_components) = vector.split_at(height / 2);
        let mut sums = NO_SUMS;
        // SAFETY: a kernel is only used where it can run.
        let is_farther = unsafe {
            K::add_distances(&mut sums, block, vector) > best.0
                || K::add_distances(&mut sums, others, other_components) > best.0
        };
        if is_farther {
            return;
        }
        let numbers = (number * WIDTH) as u32..count as u32;
        for (sum, number) in sums.0.iter().zip(numbers) {
            best = best.min((*sum, number));
        }
    };
    // The block of the guess first. Its best is a bound for the others.
    let first = guess as usize / WIDTH;
    look(first);
    for number in 0..blocks.len() / height {
        if number != first {
            look(number);
        }
    }
    best.1
}
