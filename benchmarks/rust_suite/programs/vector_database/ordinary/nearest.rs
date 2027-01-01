//! Keeps the closest of many points.

use std::collections::BinaryHeap;

use crate::points::Near;

pub struct Nearest {
    limit: usize,
    /// The farthest is on top.
    heap: BinaryHeap<Near>,
}

impl Nearest {
    pub fn new(limit: usize) -> Nearest {
        Nearest {
            limit,
            heap: BinaryHeap::new(),
        }
    }

    pub fn offer(&mut self, near: Near) {
        if self.heap.len() < self.limit {
            self.heap.push(near);
        } else if let Some(mut farthest) = self.heap.peek_mut() {
            if near < *farthest {
                *farthest = near;
            }
        }
    }

    /// The points that were kept, closest first.
    pub fn into_sorted(self) -> Vec<Near> {
        self.heap.into_sorted_vec()
    }
}

impl Extend<Near> for Nearest {
    fn extend<I: IntoIterator<Item = Near>>(&mut self, points: I) {
        for near in points {
            self.offer(near);
        }
    }
}
