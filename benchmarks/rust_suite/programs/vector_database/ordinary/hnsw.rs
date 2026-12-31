//! The HNSW index: layers of links between close points.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use crate::points::{Near, Points};

pub const MOST_LAYERS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HnswOptions {
    pub m: u32,
    pub ef: u32,
    pub seed: u32,
}

impl HnswOptions {
    pub const DEFAULT: HnswOptions = HnswOptions {
        m: 8,
        ef: 40,
        seed: 1,
    };

    pub fn in_range(self) -> bool {
        (2..=64).contains(&self.m)
            && (1..=1000).contains(&self.ef)
            && (1..=2_147_483_646).contains(&self.seed)
    }

    /// The most links that a node may have on a layer.
    pub fn limit(self, layer: usize) -> usize {
        if layer == 0 {
            2 * self.m as usize
        } else {
            self.m as usize
        }
    }
}

pub struct Hnsw {
    pub options: HnswOptions,
    pub state: u32,
    pub entry: Option<u32>,
    pub top: usize,
    /// For each slot its layers, each a list of slots. No layers for a slot
    /// that is not a node.
    pub links: Vec<Vec<Vec<u32>>>,
}

impl Hnsw {
    pub fn build(options: HnswOptions, points: &Points) -> Hnsw {
        let mut index = Hnsw {
            options,
            state: options.seed,
            entry: None,
            top: 0,
            links: Vec::new(),
        };
        for slot in points.live_slots() {
            index.add(points, slot);
        }
        index.links.resize_with(points.len(), Vec::new);
        index
    }

    fn next_random(&mut self) -> u32 {
        self.state = (u64::from(self.state) * 48_271 % 2_147_483_647) as u32;
        self.state
    }

    /// Adds a slot after all that are in the index.
    pub fn add(&mut self, points: &Points, slot: u32) {
        let mut height = 0;
        while height < MOST_LAYERS - 1 && self.next_random().is_multiple_of(self.options.m) {
            height += 1;
        }
        self.links.resize_with(slot as usize, Vec::new);
        self.links.push(vec![Vec::new(); height + 1]);
        let Some(entry) = self.entry else {
            self.entry = Some(slot);
            self.top = height;
            return;
        };

        let vector = points.vector(slot);
        let mut at = points.near(vector, entry);
        for layer in (height + 1..=self.top).rev() {
            at = self.greedy(points, vector, at, layer);
        }
        for layer in (0..=height.min(self.top)).rev() {
            let found = self.walk(points, vector, at, self.options.ef as usize, layer, |_| {
                true
            });
            for near in choose(points, &found, self.options.m as usize) {
                self.links[slot as usize][layer].push(near);
                self.link_back(points, near, slot, layer);
            }
            at = found[0];
        }
        if height > self.top {
            self.top = height;
            self.entry = Some(slot);
        }
    }

    /// Adds a link and drops the worst choices when there are too many.
    fn link_back(&mut self, points: &Points, from: u32, to: u32, layer: usize) {
        let limit = self.options.limit(layer);
        let links = &mut self.links[from as usize][layer];
        links.push(to);
        if links.len() > limit {
            let vector = points.vector(from);
            let mut linked: Vec<Near> = links
                .iter()
                .map(|slot| points.near(vector, *slot))
                .collect();
            linked.sort_unstable();
            *links = choose(points, &linked, limit);
        }
    }

    /// Follows the links of a layer to a point that has none closer.
    fn greedy(&self, points: &Points, query: &[i32], mut at: Near, layer: usize) -> Near {
        loop {
            let links = &self.links[at.slot as usize][layer];
            let closest = links.iter().map(|slot| points.near(query, *slot)).min();
            match closest {
                Some(near) if near < at => at = near,
                _ => return at,
            }
        }
    }

    /// The `width` closest points that match and that a best-first walk from
    /// `at` meets, closest first.
    fn walk(
        &self,
        points: &Points,
        query: &[i32],
        at: Near,
        width: usize,
        layer: usize,
        matches: impl Fn(u32) -> bool,
    ) -> Vec<Near> {
        let mut seen = HashSet::from([at.slot]);
        let mut waiting = BinaryHeap::from([Reverse(at)]);
        let mut best = Vec::with_capacity(width + 1);
        if matches(at.slot) {
            best.push(at);
        }
        while let Some(Reverse(next)) = waiting.pop() {
            if best.len() == width && next > best[width - 1] {
                break;
            }
            for slot in &self.links[next.slot as usize][layer] {
                if !seen.insert(*slot) {
                    continue;
                }
                let near = points.near(query, *slot);
                if best.len() < width || near < best[width - 1] {
                    waiting.push(Reverse(near));
                    if matches(*slot) {
                        best.insert(best.partition_point(|other| *other < near), near);
                        best.truncate(width);
                    }
                }
            }
        }
        best
    }

    /// The closest live points that match, at most `width`.
    pub fn search(
        &self,
        points: &Points,
        query: &[i32],
        width: usize,
        matches: impl Fn(u32) -> bool,
    ) -> Vec<Near> {
        let Some(entry) = self.entry else {
            return Vec::new();
        };
        let mut at = points.near(query, entry);
        for layer in (1..=self.top).rev() {
            at = self.greedy(points, query, at, layer);
        }
        self.walk(points, query, at, width, 0, |slot| {
            points.is_live(slot) && matches(slot)
        })
    }
}

/// At most `count` of the points in `found`, without those that are closer to
/// one chosen before than to the point that `found` is ordered by.
fn choose(points: &Points, found: &[Near], count: usize) -> Vec<u32> {
    let mut chosen: Vec<u32> = Vec::with_capacity(count + 1);
    for near in found {
        if chosen.len() == count {
            break;
        }
        let vector = points.vector(near.slot);
        if chosen
            .iter()
            .all(|other| points.metric.key(vector, points.vector(*other)) >= near.key)
        {
            chosen.push(near.slot);
        }
    }
    chosen
}
