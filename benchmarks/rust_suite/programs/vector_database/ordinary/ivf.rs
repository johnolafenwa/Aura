//! The IVF index: points in lists around k-means centres.

use crate::math::rounded_div;
use crate::points::{squared_distance, Points};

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
    dim: usize,
    /// The components of all centres, one after the other.
    pub centres: Vec<i32>,
    /// The live slots around each centre, ascending.
    pub lists: Vec<Vec<u32>>,
}

impl Ivf {
    pub fn build(options: IvfOptions, points: &Points) -> Ivf {
        let live: Vec<u32> = points.live_slots().collect();
        let k = live.len().min(options.lists as usize);
        let centres = (0..k)
            .flat_map(|i| points.vector(live[i * live.len() / k]))
            .copied()
            .collect();
        let mut ivf = Ivf::from_parts(options, points.dim, centres, vec![Vec::new(); k]);

        let samples = live.len().min(64 * k);
        let sample: Vec<u32> = (0..samples)
            .map(|j| live[j * live.len() / samples])
            .collect();
        for _ in 0..options.rounds {
            ivf.improve(points, &sample);
        }
        for slot in live {
            let list = ivf.closest_centre(points.vector(slot));
            ivf.lists[list].push(slot);
        }
        ivf
    }

    pub fn from_parts(
        options: IvfOptions,
        dim: usize,
        centres: Vec<i32>,
        lists: Vec<Vec<u32>>,
    ) -> Ivf {
        Ivf {
            options,
            dim,
            centres,
            lists,
        }
    }

    /// Moves each centre to the mean of the sample points closest to it.
    fn improve(&mut self, points: &Points, sample: &[u32]) {
        let mut sums = vec![0_i64; self.centres.len()];
        let mut counts = vec![0_i64; self.lists.len()];
        for slot in sample {
            let vector = points.vector(*slot);
            let centre = self.closest_centre(vector);
            counts[centre] += 1;
            for (sum, x) in sums[centre * self.dim..].iter_mut().zip(vector) {
                *sum += i64::from(*x);
            }
        }
        let centres = self.centres.chunks_exact_mut(self.dim);
        for ((centre, sums), count) in centres.zip(sums.chunks_exact(self.dim)).zip(counts) {
            if count > 0 {
                for (x, sum) in centre.iter_mut().zip(sums) {
                    *x = rounded_div(*sum, count) as i32;
                }
            }
        }
    }

    pub fn centres(&self) -> impl Iterator<Item = &[i32]> + '_ {
        self.centres.chunks_exact(self.dim)
    }

    /// The lowest number wins a tie. There is at least one centre.
    fn closest_centre(&self, vector: &[i32]) -> usize {
        self.centres()
            .map(|centre| squared_distance(centre, vector))
            .enumerate()
            .min_by_key(|(_, distance)| *distance)
            .map_or(0, |(number, _)| number)
    }

    /// Adds the newest slot.
    pub fn add(&mut self, slot: u32, vector: &[i32]) {
        if self.lists.is_empty() {
            self.centres.extend_from_slice(vector);
            self.lists.push(Vec::new());
        }
        let list = self.closest_centre(vector);
        self.lists[list].push(slot);
    }

    pub fn remove(&mut self, slot: u32, vector: &[i32]) {
        let list = self.closest_centre(vector);
        if let Ok(at) = self.lists[list].binary_search(&slot) {
            self.lists[list].remove(at);
        }
    }

    /// The slots of the lists closest to the query that match, from at least
    /// `probe` lists and until there are `limit`.
    pub fn candidates(
        &self,
        points: &Points,
        query: &[i32],
        probe: usize,
        limit: usize,
        matches: impl Fn(u32) -> bool,
    ) -> Vec<u32> {
        let mut order: Vec<(i64, usize)> = self
            .centres()
            .map(|centre| points.metric.key(query, centre))
            .enumerate()
            .map(|(number, key)| (key, number))
            .collect();
        order.sort_unstable();
        let mut found = Vec::new();
        for (read, (_, list)) in order.into_iter().enumerate() {
            if read >= probe && found.len() >= limit {
                break;
            }
            found.extend(
                self.lists[list]
                    .iter()
                    .copied()
                    .filter(|slot| matches(*slot)),
            );
        }
        found
    }
}
