//! The HNSW index: layers of links between close points.
//!
//! Links are kept with their keys, and a list knows which of its links were
//! chosen together, so that a new link is only compared with the others.

use std::cell::RefCell;
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use multiversion::multiversion;

use crate::mask::Mask;
use crate::points::{Near, Points};
use crate::rows::{prefetch, with_slot_space, with_space, Query, Rows, SlotSpace, Space};
use crate::simd::{with_kernel, Kernel};

pub const MOST_LAYERS: usize = 16;
/// Twice the largest `m`.
const MOST_LINKS: usize = 128;
/// Above this many nodes a heap is faster than a list in order.
const LARGEST_POOL: usize = 200;
/// The key of a link that was read from a file. No real key is so small.
const UNKNOWN: i64 = i64::MIN;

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

/// Lists of links with room for the same number each.
struct Lists {
    limit: usize,
    counts: Vec<u8>,
    /// How many of the first links of a list were chosen together. They are
    /// in order, and none is closer to one before it than to the node.
    settled: Vec<u8>,
    slots: Vec<u32>,
    keys: Vec<i64>,
}

impl Lists {
    fn new(limit: usize) -> Lists {
        Lists {
            limit,
            counts: vec![],
            settled: vec![],
            slots: vec![],
            keys: vec![],
        }
    }

    fn reserve(&mut self, lists: usize) {
        self.counts.reserve(lists);
        self.settled.reserve(lists);
        self.slots.reserve(lists * self.limit);
        self.keys.reserve(lists * self.limit);
    }

    /// Adds empty lists until there are `lists`.
    fn grow(&mut self, lists: usize) {
        self.counts.resize(lists, 0);
        self.settled.resize(lists, 0);
        self.slots.resize(lists * self.limit, 0);
        self.keys.resize(lists * self.limit, 0);
    }

    #[inline(always)]
    fn get(&self, list: usize) -> &[u32] {
        &self.slots[list * self.limit..][..usize::from(self.counts[list])]
    }

    fn push(&mut self, list: usize, slot: u32, key: i64) {
        let at = list * self.limit + usize::from(self.counts[list]);
        self.slots[at] = slot;
        self.keys[at] = key;
        self.counts[list] += 1;
    }

    /// Replaces a list by links that were chosen together.
    fn settle(&mut self, list: usize, links: &[Link]) {
        let start = list * self.limit;
        for (i, link) in links.iter().enumerate() {
            self.slots[start + i] = link.slot;
            self.keys[start + i] = link.key;
        }
        self.counts[list] = links.len() as u8;
        self.settled[list] = links.len() as u8;
    }
}

#[derive(Clone, Copy, Default)]
struct Link {
    key: i64,
    slot: u32,
    is_settled: bool,
}

/// The nodes that a walk met, closest first. It has those that are wanted, and
/// others that lead on.
#[derive(Default)]
struct Pool {
    keys: Vec<i64>,
    /// A slot, with marks above it.
    nodes: Vec<u64>,
    /// How many wanted nodes it has.
    wanted: usize,
}

/// The node waits to be read.
const OPEN: u64 = 1 << 32;
const WANTED: u64 = 1 << 33;

impl Pool {
    fn clear(&mut self) {
        self.keys.clear();
        self.nodes.clear();
        self.wanted = 0;
    }

    /// The largest key that a new node can have, when there are `width` wanted
    /// ones already. The last of them is then the last of all.
    #[inline(always)]
    fn bound(&self, width: usize) -> i64 {
        if self.wanted < width {
            i64::MAX
        } else {
            self.keys[self.keys.len() - 1]
        }
    }

    /// Adds a node, unless it is behind `width` wanted ones, and drops all that
    /// are then behind them. Gives its place.
    #[inline(always)]
    fn insert<K: Kernel>(
        &mut self,
        ids: &[i64],
        width: usize,
        key: i64,
        node: u64,
    ) -> Option<usize> {
        // SAFETY: a kernel is only used where it can run.
        let mut place = unsafe { K::count_less(&self.keys, key) };
        while place < self.keys.len()
            && compare(
                ids,
                (self.keys[place], self.nodes[place] as u32),
                (key, node as u32),
            )
            .is_lt()
        {
            place += 1;
        }
        if self.wanted == width && place == self.keys.len() {
            return None;
        }
        self.keys.insert(place, key);
        self.nodes.insert(place, node);
        if node & WANTED != 0 {
            self.wanted += 1;
            if self.wanted > width {
                self.wanted = width;
                self.pop();
            }
            if self.wanted == width {
                while self.nodes.last().is_some_and(|node| node & WANTED == 0) {
                    self.pop();
                }
            }
        }
        Some(place)
    }

    fn pop(&mut self) {
        self.keys.pop();
        self.nodes.pop();
    }

    /// Keeps only the wanted nodes, at most `width`.
    fn finish(&mut self, width: usize) {
        let pairs = self
            .keys
            .iter()
            .zip(&self.nodes)
            .filter(|(_, node)| **node & WANTED != 0);
        let kept: Vec<(i64, u64)> = pairs.take(width).map(|(key, node)| (*key, *node)).collect();
        self.clear();
        self.keys.extend(kept.iter().map(|(key, _)| *key));
        self.nodes.extend(kept.iter().map(|(_, node)| *node));
    }

    fn iter(&self) -> impl Iterator<Item = (i64, u32)> + '_ {
        self.keys
            .iter()
            .zip(&self.nodes)
            .map(|(key, node)| (*key, *node as u32))
    }
}

/// The order of points, by key, id and slot.
#[inline(always)]
fn compare(ids: &[i64], a: (i64, u32), b: (i64, u32)) -> Ordering {
    let by_id = || (ids[a.1 as usize], a.1).cmp(&(ids[b.1 as usize], b.1));
    a.0.cmp(&b.0).then_with(by_id)
}

/// Nodes that wait to be read.
#[derive(Default)]
struct Waiting {
    /// The key and the slot of each in one number, which orders them by key.
    heap: BinaryHeap<Reverse<u128>>,
    same: Vec<u32>,
}

impl Waiting {
    fn push(&mut self, key: i64, slot: u32) {
        let key = key as u64 ^ 1 << 63;
        self.heap
            .push(Reverse(u128::from(key) << 64 | u128::from(slot)));
    }

    /// Takes the closest out.
    fn pop(&mut self, ids: &[i64]) -> Option<(i64, u32)> {
        let split = |Reverse(number)| (((number >> 64) as u64 ^ 1 << 63) as i64, number as u32);
        let (key, mut slot) = self.heap.pop().map(split)?;
        // Ids decide between equal keys, which are rare.
        while let Some((_, other)) = self.heap.peek().copied().map(split).filter(|x| x.0 == key) {
            self.heap.pop();
            let is_first = compare(ids, (key, slot), (key, other)).is_lt();
            self.same.push(if is_first { other } else { slot });
            slot = if is_first { slot } else { other };
        }
        while let Some(other) = self.same.pop() {
            self.push(key, other);
        }
        Some((key, slot))
    }
}

/// Memory that walks use again.
#[derive(Default)]
struct Scratch {
    /// The number of the last walk that saw each slot.
    seen: Vec<u8>,
    walk: u8,
    pool: Pool,
    waiting: Waiting,
}

impl Scratch {
    /// Begins a walk that has seen nothing.
    fn start(&mut self, slots: usize) {
        self.seen.resize(slots, 0);
        self.walk = self.walk.wrapping_add(1);
        if self.walk == 0 {
            self.seen.fill(0);
            self.walk = 1;
        }
        self.pool.clear();
        self.waiting.heap.clear();
    }

    /// Whether the slot is new.
    #[inline(always)]
    fn see(&mut self, slot: u32) -> bool {
        debug_assert!((slot as usize) < self.seen.len());
        // SAFETY: links lead to slots of the index, and `start` made room.
        let seen = unsafe { self.seen.get_unchecked_mut(slot as usize) };
        std::mem::replace(seen, self.walk) != self.walk
    }
}

pub struct Hnsw {
    pub options: HnswOptions,
    pub state: u32,
    pub entry: Option<u32>,
    pub top: usize,
    /// The number of layers of each slot, 0 for one that is not a node.
    heights: Vec<u8>,
    /// Layer 0, a list for each slot.
    lowest: Lists,
    /// The other layers. Those of a node are together, from `upper_starts`.
    upper: Lists,
    upper_starts: Vec<u32>,
    scratch: RefCell<Scratch>,
}

impl Hnsw {
    fn new(options: HnswOptions, state: u32) -> Hnsw {
        Hnsw {
            options,
            state,
            entry: None,
            top: 0,
            heights: Vec::new(),
            lowest: Lists::new(options.limit(0)),
            upper: Lists::new(options.limit(1)),
            upper_starts: Vec::new(),
            scratch: RefCell::default(),
        }
    }

    pub fn build(options: HnswOptions, points: &Points) -> Hnsw {
        let mut index = Hnsw::new(options, options.seed);
        index.lowest.reserve(points.len());
        points.live.iter().for_each(|slot| index.add(points, slot));
        index.add_layers(points.len(), 0);
        index
    }

    /// An index that was read from a file: the layers of each slot with their
    /// links. The caller has checked them.
    pub fn from_parts(
        options: HnswOptions,
        state: u32,
        entry: Option<u32>,
        top: usize,
        layers: &[Vec<Vec<u32>>],
    ) -> Hnsw {
        let mut index = Hnsw::new(options, state);
        index.lowest.reserve(layers.len());
        for (slot, layers) in layers.iter().enumerate() {
            index.add_layers(slot + 1, layers.len());
            for (layer, links) in layers.iter().enumerate() {
                let (lists, list) = index.lists(slot as u32, layer);
                links
                    .iter()
                    .for_each(|link| lists.push(list, *link, UNKNOWN));
            }
        }
        index.entry = entry;
        index.top = top;
        index
    }

    /// Goes up to `slots` slots. The last one gets `height` layers.
    fn add_layers(&mut self, slots: usize, height: usize) {
        if slots == self.heights.len() {
            return;
        }
        let upper = self.upper.counts.len();
        self.heights.resize(slots, 0);
        self.heights[slots - 1] = height as u8;
        self.upper_starts.resize(slots, upper as u32);
        self.lowest.grow(slots);
        self.upper.grow(upper + height.saturating_sub(1));
    }

    fn lists(&mut self, slot: u32, layer: usize) -> (&mut Lists, usize) {
        if layer == 0 {
            (&mut self.lowest, slot as usize)
        } else {
            (
                &mut self.upper,
                self.upper_starts[slot as usize] as usize + layer - 1,
            )
        }
    }

    pub fn height(&self, slot: u32) -> usize {
        self.heights
            .get(slot as usize)
            .map_or(0, |height| usize::from(*height))
    }

    /// The links of a slot on one of its layers.
    #[inline(always)]
    pub fn links(&self, slot: u32, layer: usize) -> &[u32] {
        if layer == 0 {
            self.lowest.get(slot as usize)
        } else {
            self.upper
                .get(self.upper_starts[slot as usize] as usize + layer - 1)
        }
    }

    #[inline(always)]
    fn prefetch_links(&self, slot: u32, layer: usize) {
        if layer == 0 {
            let start = slot as usize * self.lowest.limit;
            prefetch(&self.lowest.slots, start);
            prefetch(&self.lowest.slots, start + 16);
        }
    }

    pub fn nodes(&self) -> usize {
        self.heights.iter().filter(|height| **height > 0).count()
    }

    /// The links on layer 0.
    pub fn lowest_links(&self) -> usize {
        self.lowest
            .counts
            .iter()
            .map(|count| usize::from(*count))
            .sum()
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
        self.add_layers(slot as usize + 1, height + 1);
        let Some(entry) = self.entry else {
            self.entry = Some(slot);
            self.top = height;
            return;
        };
        with_slot_space!(points.rows, S => link::<S>(self, &points.rows, &points.ids, slot, entry));
        if height > self.top {
            self.top = height;
            self.entry = Some(slot);
        }
    }

    /// The `limit` closest of the `width` closest slots of a set that a
    /// search meets.
    pub fn search(
        &self,
        points: &Points,
        query: &Query,
        width: usize,
        limit: usize,
        slots: &Mask,
    ) -> Vec<Near> {
        let Some(entry) = self.entry else {
            return Vec::new();
        };
        let mut scratch = self.scratch.borrow_mut();
        let ids = &points.ids;
        with_space!(&points.rows, query, space => {
            search(self, space, ids, entry, width, slots, &mut scratch);
        });
        let found = scratch.pool.iter().take(limit);
        found
            .map(|(key, slot)| Near {
                key,
                id: ids[slot as usize],
                slot,
            })
            .collect()
    }
}

/// Links a new slot to the nodes that are there.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512dq+avx512vl+bmi1+bmi2+popcnt",
    "x86_64+avx2+bmi1+bmi2+popcnt"
))]
fn link<'a, S: SlotSpace<'a>>(
    index: &mut Hnsw,
    rows: &'a Rows,
    ids: &[i64],
    slot: u32,
    entry: u32,
) {
    with_kernel!(K => link_with::<K, S>(index, rows, ids, slot, entry))
}

#[inline(always)]
fn link_with<'a, K: Kernel, S: SlotSpace<'a>>(
    index: &mut Hnsw,
    rows: &'a Rows,
    ids: &[i64],
    slot: u32,
    entry: u32,
) {
    let space = S::of(rows, slot);
    let height = index.height(slot) - 1;
    let mut scratch = index.scratch.take();
    let mut at = (space.key::<K>(entry), entry);
    for layer in (height + 1..=index.top).rev() {
        at = greedy::<K, S>(index, space, ids, at, layer);
    }
    let mut chosen = Vec::with_capacity(index.options.m as usize);
    for layer in (0..=height.min(index.top)).rev() {
        walk::<K, S>(
            index,
            space,
            ids,
            at,
            index.options.ef as usize,
            layer,
            |_| true,
            &mut scratch,
        );
        chosen.clear();
        for (key, slot) in scratch.pool.iter() {
            let from = S::of(rows, slot);
            if chosen
                .iter()
                .all(|other: &Link| !from.is_closer::<K>(other.slot, key))
            {
                chosen.push(Link {
                    key,
                    slot,
                    is_settled: true,
                });
                if chosen.len() == index.options.m as usize {
                    break;
                }
            }
        }
        let (lists, list) = index.lists(slot, layer);
        lists.settle(list, &chosen);
        for link in &chosen {
            let (lists, list) = index.lists(link.slot, layer);
            link_back::<K, S, _>(
                S::of(rows, link.slot),
                |slot| S::of(rows, slot),
                ids,
                lists,
                list,
                *link,
                slot,
            );
        }
        at = (scratch.pool.keys[0], scratch.pool.nodes[0] as u32);
    }
    index.scratch.replace(scratch);
}

/// Adds the link from an older node to the new one. When there are too many,
/// it chooses among them.
#[inline(always)]
fn link_back<K: Kernel, S: Space, F: Fn(u32) -> S>(
    node: S,
    space_of: F,
    ids: &[i64],
    lists: &mut Lists,
    list: usize,
    link: Link,
    new: u32,
) {
    let count = usize::from(lists.counts[list]);
    if count < lists.limit {
        lists.push(list, new, link.key);
        return;
    }

    // All links in order. The settled ones are already.
    let settled = usize::from(lists.settled[list]);
    let mut links = [Link::default(); MOST_LINKS + 1];
    let start = list * lists.limit;
    for i in 0..=count {
        let link = if i == count {
            Link {
                key: link.key,
                slot: new,
                is_settled: false,
            }
        } else {
            let (slot, mut key) = (lists.slots[start + i], lists.keys[start + i]);
            if key == UNKNOWN {
                key = node.key::<K>(slot);
            }
            Link {
                key,
                slot,
                is_settled: i < settled,
            }
        };
        let mut at = i;
        while at > 0
            && !link.is_settled
            && compare(
                ids,
                (link.key, link.slot),
                (links[at - 1].key, links[at - 1].slot),
            )
            .is_lt()
        {
            links[at] = links[at - 1];
            at -= 1;
        }
        links[at] = link;
    }

    let mut chosen = 0;
    for i in 0..=count {
        if chosen == lists.limit {
            break;
        }
        let link = links[i];
        let space = space_of(link.slot);
        let fits = links[..chosen].iter().all(|other| {
            link.is_settled && other.is_settled || !space.is_closer::<K>(other.slot, link.key)
        });
        if fits {
            links[chosen] = link;
            chosen += 1;
        }
    }
    lists.settle(list, &links[..chosen]);
}

/// Follows the links of a layer to a node that has none closer.
#[inline(always)]
fn greedy<K: Kernel, S: Space>(
    index: &Hnsw,
    space: S,
    ids: &[i64],
    mut at: (i64, u32),
    layer: usize,
) -> (i64, u32) {
    loop {
        let before = at;
        for slot in index.links(at.1, layer) {
            if let Some(key) = space.key_within::<K>(*slot, at.0) {
                if compare(ids, (key, *slot), at).is_lt() {
                    at = (key, *slot);
                }
            }
        }
        if at == before {
            return at;
        }
    }
}

/// Links that a walk looks at together.
struct Batch {
    fresh: [u32; MOST_LINKS],
    screened: [(i64, u32); MOST_LINKS],
}

impl Batch {
    fn new() -> Batch {
        Batch {
            fresh: [0; MOST_LINKS],
            screened: [(0, 0); MOST_LINKS],
        }
    }

    /// The links that the walk has not seen and that can be within the bound,
    /// as `Space::screen` gives them.
    #[inline(always)]
    fn screen<K: Kernel, S: Space>(
        &mut self,
        links: &[u32],
        space: S,
        bound: i64,
        scratch: &mut Scratch,
    ) -> &[(i64, u32)] {
        let mut count = 0;
        for slot in links {
            self.fresh[count] = *slot;
            count += usize::from(scratch.see(*slot));
        }
        let fresh = &self.fresh[..count];
        fresh.iter().for_each(|slot| space.prefetch(*slot));
        let count = space.screen::<K>(fresh, bound, &mut self.screened);
        &self.screened[..count]
    }
}

/// Leaves the `width` closest wanted nodes that a best-first walk from `start`
/// meets in the pool, closest first.
///
/// The walk ends at a node that is behind `width` wanted ones. The pool drops
/// such nodes, so it holds all that wait.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn walk<K: Kernel, S: Space>(
    index: &Hnsw,
    space: S,
    ids: &[i64],
    start: (i64, u32),
    width: usize,
    layer: usize,
    is_wanted: impl Fn(u32) -> bool,
    scratch: &mut Scratch,
) {
    let node = |slot| u64::from(slot) | OPEN | if is_wanted(slot) { WANTED } else { 0 };
    scratch.start(index.heights.len());
    scratch.see(start.1);
    scratch.pool.insert::<K>(ids, width, start.0, node(start.1));
    let mut batch = Batch::new();
    let mut next = 0;
    while next < scratch.pool.nodes.len() {
        let current = scratch.pool.nodes[next];
        if current & OPEN == 0 {
            next += 1;
            continue;
        }
        scratch.pool.nodes[next] = current & !OPEN;
        let links = index.links(current as u32, layer);
        let bound = scratch.pool.bound(width);
        for screened in batch.screen::<K, S>(links, space, bound, scratch) {
            let key = space.screened_key::<K>(*screened);
            if key <= scratch.pool.bound(width) {
                let place = scratch.pool.insert::<K>(ids, width, key, node(screened.1));
                if let Some(place) = place {
                    index.prefetch_links(screened.1, layer);
                    next = next.min(place);
                }
            }
        }
    }
}

/// The same on layer 0 for few wanted nodes. The others that wait are in a
/// heap, as there can be very many.
#[inline(always)]
fn walk_far<K: Kernel, S: Space>(
    index: &Hnsw,
    space: S,
    ids: &[i64],
    start: (i64, u32),
    width: usize,
    slots: &Mask,
    scratch: &mut Scratch,
) {
    let node = |slot: u32| u64::from(slot) | WANTED;
    scratch.start(index.heights.len());
    scratch.see(start.1);
    scratch.waiting.push(start.0, start.1);
    if slots.contains(start.1) {
        scratch.pool.insert::<K>(ids, width, start.0, node(start.1));
    }
    let mut batch = Batch::new();
    while let Some(next) = scratch.waiting.pop(ids) {
        let bound = scratch.pool.bound(width);
        if scratch.pool.wanted == width {
            let last = scratch.pool.nodes[scratch.pool.nodes.len() - 1] as u32;
            if compare(ids, next, (bound, last)).is_gt() {
                break;
            }
        }
        let links = index.links(next.1, 0);
        for screened in batch.screen::<K, S>(links, space, bound, scratch) {
            let (key, slot) = (space.screened_key::<K>(*screened), screened.1);
            let is_near = scratch.pool.wanted < width || {
                let last = scratch.pool.keys.len() - 1;
                let last = (scratch.pool.keys[last], scratch.pool.nodes[last] as u32);
                compare(ids, (key, slot), last).is_lt()
            };
            if is_near {
                index.prefetch_links(slot, 0);
                scratch.waiting.push(key, slot);
                if slots.contains(slot) {
                    scratch.pool.insert::<K>(ids, width, key, node(slot));
                }
            }
        }
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512dq+avx512vl+bmi1+bmi2+popcnt",
    "x86_64+avx2+bmi1+bmi2+popcnt"
))]
fn search<S: Space>(
    index: &Hnsw,
    space: S,
    ids: &[i64],
    entry: u32,
    width: usize,
    slots: &Mask,
    scratch: &mut Scratch,
) {
    with_kernel!(K => search_with::<K, S>(index, space, ids, entry, width, slots, scratch))
}

#[inline(always)]
fn search_with<K: Kernel, S: Space>(
    index: &Hnsw,
    space: S,
    ids: &[i64],
    entry: u32,
    width: usize,
    slots: &Mask,
    scratch: &mut Scratch,
) {
    let mut at = (space.key::<K>(entry), entry);
    for layer in (1..=index.top).rev() {
        at = greedy::<K, S>(index, space, ids, at, layer);
    }
    // About how many nodes the pool would hold.
    let nodes = width * ids.len() / slots.count().max(1);
    if nodes <= LARGEST_POOL {
        walk::<K, S>(
            index,
            space,
            ids,
            at,
            width,
            0,
            |slot| slots.contains(slot),
            scratch,
        );
        scratch.pool.finish(width);
    } else {
        walk_far::<K, S>(index, space, ids, at, width, slots, scratch);
    }
}
