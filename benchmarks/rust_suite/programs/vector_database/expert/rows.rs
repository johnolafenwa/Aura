//! The vectors of a collection, and the keys that rank them.
//!
//! Most vectors have small components. Then 16 bits hold each, and a key is a
//! sum of 32 bits. Unit vectors are kept in two parts: rounded to 16 bits,
//! which tells most comparisons, and the rest in 8 bits.

use crate::points::Metric;
use crate::simd::{Bytes, Kernel, Narrow, Wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Narrow rows are exact and their keys fit 32 bits.
    Small,
    /// Unit vectors, rounded in narrow rows and with a row for the rest.
    Unit,
    /// Only wide rows.
    Large,
}

/// A narrow component of a unit vector counts 2 to the power of this many
/// units, and the rest is at most half of that.
const REST_BITS: u32 = 5;
const STEP: i32 = 1 << REST_BITS;
/// Above the length of every unit vector. Its integer square root can be a
/// little short, so vectors can be a little long.
const LONGEST_UNIT: i64 = 1_020_000;

pub struct Rows {
    pub metric: Metric,
    pub dim: usize,
    pub shape: Shape,
    /// The largest component that `Shape::Small` allows.
    small: i32,
    narrow_lanes: usize,
    wide_lanes: usize,
    /// How far the product of two narrow rows can be from that of the unit
    /// vectors.
    error: i64,
    narrow: Vec<Narrow>,
    rest: Vec<Bytes>,
    wide: Vec<Wide>,
}

/// See `UnitSpace`.
fn largest_error(dim: i64) -> i64 {
    // The sum of the sizes of the components of a vector is at most its length
    // times the root of `dim`. In the narrow form each is at most half a unit
    // larger.
    let root = dim.isqrt() + 1;
    let (step, half) = (i64::from(STEP), i64::from(STEP) / 2);
    let sizes = LONGEST_UNIT / step * root + dim;
    2 * step * half * sizes + half * half * dim
}

fn push_narrow(out: &mut Vec<Narrow>, vector: &[i32], convert: impl Fn(i32) -> i16) {
    for part in vector.chunks(32) {
        let mut lane = Narrow([0; 32]);
        for (to, from) in lane.0.iter_mut().zip(part) {
            *to = convert(*from);
        }
        out.push(lane);
    }
}

fn push_wide(out: &mut Vec<Wide>, vector: &[i32]) {
    for part in vector.chunks(16) {
        let mut lane = Wide([0; 16]);
        lane.0[..part.len()].copy_from_slice(part);
        out.push(lane);
    }
}

fn rounded(x: i32) -> i16 {
    ((x + STEP / 2) >> REST_BITS) as i16
}

fn push_rest(out: &mut Vec<Bytes>, vector: &[i32]) {
    for part in vector.chunks(32) {
        let mut lane = Bytes([0; 32]);
        for (to, x) in lane.0.iter_mut().zip(part) {
            *to = (*x - i32::from(rounded(*x)) * STEP) as i8;
        }
        out.push(lane);
    }
}

/// A vector to compare with rows.
pub struct Query {
    components: Vec<i32>,
    narrow: Vec<Narrow>,
    rest: Vec<Bytes>,
    wide: Vec<Wide>,
    /// Whether it is as small as the rows.
    is_small: bool,
}

impl Rows {
    pub fn new(metric: Metric, dim: usize) -> Rows {
        // Two components of this size are at most 2^15 apart, and the sum of
        // `dim` products of differences or components fits 31 bits.
        let largest = (i32::MAX / dim as i32).isqrt();
        let small = if metric == Metric::L2 {
            largest / 2
        } else {
            largest
        };
        Rows {
            metric,
            dim,
            shape: if metric == Metric::Cosine {
                Shape::Unit
            } else {
                Shape::Small
            },
            small: small.min(16_000),
            narrow_lanes: dim.div_ceil(32),
            wide_lanes: dim.div_ceil(16),
            error: largest_error(dim as i64),
            narrow: Vec::new(),
            rest: Vec::new(),
            wide: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        if self.shape == Shape::Large {
            self.wide.len() / self.wide_lanes
        } else {
            self.narrow.len() / self.narrow_lanes
        }
    }

    pub fn reserve(&mut self, rows: usize) {
        match self.shape {
            Shape::Small => self.narrow.reserve(rows * self.narrow_lanes),
            Shape::Unit => {
                self.narrow.reserve(rows * self.narrow_lanes);
                self.rest.reserve(rows * self.narrow_lanes);
            }
            Shape::Large => self.wide.reserve(rows * self.wide_lanes),
        }
    }

    /// Whether a vector fits the shape of the rows.
    fn fits(&self, vector: &[i32]) -> bool {
        match self.shape {
            Shape::Small => self.is_small(vector),
            // Only a file can hold a longer one.
            Shape::Unit => {
                let squares: i64 = vector.iter().map(|x| i64::from(*x) * i64::from(*x)).sum();
                squares <= LONGEST_UNIT * LONGEST_UNIT
            }
            Shape::Large => true,
        }
    }

    fn is_small(&self, vector: &[i32]) -> bool {
        vector.iter().fold(0, |most, x| most.max(x.abs())) <= self.small
    }

    pub fn push(&mut self, vector: &[i32]) {
        if !self.fits(vector) {
            self.enlarge();
        }
        match self.shape {
            Shape::Small => push_narrow(&mut self.narrow, vector, |x| x as i16),
            Shape::Unit => {
                push_narrow(&mut self.narrow, vector, rounded);
                push_rest(&mut self.rest, vector);
            }
            Shape::Large => push_wide(&mut self.wide, vector),
        }
    }

    fn enlarge(&mut self) {
        let mut row = Vec::new();
        for slot in 0..self.len() as u32 {
            row.clear();
            self.extend_row(slot, &mut row);
            push_wide(&mut self.wide, &row);
        }
        self.narrow = Vec::new();
        self.rest = Vec::new();
        self.shape = Shape::Large;
    }

    #[inline(always)]
    fn narrow(&self, slot: u32) -> &[Narrow] {
        lanes(&self.narrow, self.narrow_lanes, slot)
    }

    #[inline(always)]
    fn rest(&self, slot: u32) -> &[Bytes] {
        lanes(&self.rest, self.narrow_lanes, slot)
    }

    #[inline(always)]
    fn wide(&self, slot: u32) -> &[Wide] {
        lanes(&self.wide, self.wide_lanes, slot)
    }

    /// Appends the components of a row to `out`.
    pub fn extend_row(&self, slot: u32, out: &mut Vec<i32>) {
        let start = out.len();
        if self.shape == Shape::Large {
            out.extend(self.wide(slot).iter().flat_map(|lane| lane.0));
        } else {
            out.extend(
                self.narrow(slot)
                    .iter()
                    .flat_map(|lane| lane.0.map(i32::from)),
            );
        }
        out.truncate(start + self.dim);
        if self.shape == Shape::Unit {
            let rest = self.rest(slot).iter().flat_map(|lane| lane.0);
            out[start..]
                .iter_mut()
                .zip(rest)
                .for_each(|(x, y)| *x = *x * STEP + i32::from(y));
        }
    }

    pub fn row(&self, slot: u32) -> Vec<i32> {
        let mut row = Vec::with_capacity(self.dim);
        self.extend_row(slot, &mut row);
        row
    }

    pub fn query(&self, vector: &[i32]) -> Query {
        let mut query = Query {
            components: vector.to_vec(),
            narrow: Vec::new(),
            rest: Vec::new(),
            wide: Vec::new(),
            is_small: self.is_small(vector),
        };
        match self.shape {
            Shape::Small => push_narrow(&mut query.narrow, vector, |x| x as i16),
            Shape::Unit => {
                push_narrow(&mut query.narrow, vector, rounded);
                push_rest(&mut query.rest, vector);
            }
            Shape::Large => push_wide(&mut query.wide, vector),
        }
        query
    }
}

#[inline(always)]
fn lanes<T>(rows: &[T], count: usize, slot: u32) -> &[T] {
    let start = slot as usize * count;
    debug_assert!(start + count <= rows.len());
    // SAFETY: only slots of the collection are asked for. The links and lists
    // of an index that comes from a file are checked when it is read.
    unsafe { rows.get_unchecked(start..start + count) }
}

/// Gives the keys of slots for one vector.
pub trait Space: Copy {
    fn key<K: Kernel>(&self, slot: u32) -> i64;

    /// The key, or nothing when it is above the bound.
    #[inline(always)]
    fn key_within<K: Kernel>(&self, slot: u32, bound: i64) -> Option<i64> {
        Some(self.key::<K>(slot)).filter(|key| *key <= bound)
    }

    /// Whether the key is less than another.
    #[inline(always)]
    fn is_closer<K: Kernel>(&self, slot: u32, key: i64) -> bool {
        self.key::<K>(slot) < key
    }

    fn prefetch(&self, slot: u32);

    /// Puts the slots whose key can be within the bound in `found`, each with
    /// a number for `screened_key`, and gives how many there are.
    #[inline(always)]
    fn screen<K: Kernel>(&self, slots: &[u32], bound: i64, found: &mut [(i64, u32)]) -> usize {
        let mut count = 0;
        for slot in slots {
            let key = self.key::<K>(*slot);
            found[count] = (key, *slot);
            count += usize::from(key <= bound);
        }
        count
    }

    /// The key of a slot that `screen` found.
    #[inline(always)]
    fn screened_key<K: Kernel>(&self, (number, _): (i64, u32)) -> i64 {
        number
    }
}

/// A space whose vector is a slot.
pub trait SlotSpace<'a>: Space {
    fn of(rows: &'a Rows, slot: u32) -> Self;
}

/// Asks for the cache line of an item that is needed soon.
#[inline(always)]
pub fn prefetch<T>(rows: &[T], at: usize) {
    #[cfg(target_arch = "x86_64")]
    if let Some(row) = rows.get(at) {
        use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
        // SAFETY: every x86-64 processor has the instruction.
        unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(row).cast()) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (rows, at);
}

#[derive(Clone, Copy)]
pub struct SmallSpace<'a, const L2: bool> {
    rows: &'a Rows,
    vector: &'a [Narrow],
}

impl<const L2: bool> Space for SmallSpace<'_, L2> {
    #[inline(always)]
    fn key<K: Kernel>(&self, slot: u32) -> i64 {
        let row = self.rows.narrow(slot);
        // SAFETY: a kernel is only used where it can run.
        i64::from(unsafe {
            if L2 {
                K::narrow_distance(row, self.vector)
            } else {
                -K::narrow_dot(row, self.vector)
            }
        })
    }

    #[inline(always)]
    fn prefetch(&self, slot: u32) {
        prefetch(&self.rows.narrow, slot as usize * self.rows.narrow_lanes);
    }
}

impl<'a, const L2: bool> SlotSpace<'a> for SmallSpace<'a, L2> {
    #[inline(always)]
    fn of(rows: &'a Rows, slot: u32) -> Self {
        SmallSpace {
            rows,
            vector: rows.narrow(slot),
        }
    }
}

/// A row is `STEP` times its narrow form plus the rest. So the product of two
/// rows is `STEP^2` times that of their narrow forms, and at most
/// `Rows::error` more or less.
#[derive(Clone, Copy)]
pub struct UnitSpace<'a> {
    rows: &'a Rows,
    narrow: &'a [Narrow],
    rest: &'a [Bytes],
}

impl UnitSpace<'_> {
    /// About the product with a slot.
    #[inline(always)]
    fn estimate<K: Kernel>(&self, slot: u32) -> i64 {
        // SAFETY: a kernel is only used where it can run.
        let product = unsafe { K::narrow_dot(self.rows.narrow(slot), self.narrow) };
        i64::from(product) * i64::from(STEP * STEP)
    }

    /// What the estimate lacks. It fits 32 bits: a narrow form is not longer
    /// than 32,000 and a rest not longer than 725.
    #[inline(always)]
    fn correction<K: Kernel>(&self, slot: u32) -> i64 {
        let (row, rest) = (self.rows.narrow(slot), self.rows.rest(slot));
        // SAFETY: a kernel is only used where it can run.
        i64::from(unsafe { K::rest_dot::<REST_BITS>(row, rest, self.narrow, self.rest) })
    }
}

impl Space for UnitSpace<'_> {
    #[inline(always)]
    fn key<K: Kernel>(&self, slot: u32) -> i64 {
        -(self.estimate::<K>(slot) + self.correction::<K>(slot))
    }

    #[inline(always)]
    fn key_within<K: Kernel>(&self, slot: u32, bound: i64) -> Option<i64> {
        let estimate = self.estimate::<K>(slot);
        if estimate + self.rows.error < bound.saturating_neg() {
            return None;
        }
        Some(-(estimate + self.correction::<K>(slot))).filter(|key| *key <= bound)
    }

    #[inline(always)]
    fn is_closer<K: Kernel>(&self, slot: u32, key: i64) -> bool {
        let gap = self.estimate::<K>(slot) + key;
        if gap.abs() > self.rows.error {
            gap > 0
        } else {
            gap + self.correction::<K>(slot) > 0
        }
    }

    #[inline(always)]
    fn screen<K: Kernel>(&self, slots: &[u32], bound: i64, found: &mut [(i64, u32)]) -> usize {
        let least = bound.saturating_neg().saturating_sub(self.rows.error);
        let mut count = 0;
        for slot in slots {
            let estimate = self.estimate::<K>(*slot);
            found[count] = (estimate, *slot);
            count += usize::from(estimate >= least);
        }
        for (_, slot) in &found[..count] {
            prefetch(&self.rows.rest, *slot as usize * self.rows.narrow_lanes);
        }
        count
    }

    #[inline(always)]
    fn screened_key<K: Kernel>(&self, (estimate, slot): (i64, u32)) -> i64 {
        -(estimate + self.correction::<K>(slot))
    }

    #[inline(always)]
    fn prefetch(&self, slot: u32) {
        prefetch(&self.rows.narrow, slot as usize * self.rows.narrow_lanes);
    }
}

impl<'a> SlotSpace<'a> for UnitSpace<'a> {
    #[inline(always)]
    fn of(rows: &'a Rows, slot: u32) -> Self {
        UnitSpace {
            rows,
            narrow: rows.narrow(slot),
            rest: rows.rest(slot),
        }
    }
}

#[derive(Clone, Copy)]
pub struct LargeSpace<'a, const L2: bool> {
    rows: &'a Rows,
    vector: &'a [Wide],
}

impl<const L2: bool> Space for LargeSpace<'_, L2> {
    #[inline(always)]
    fn key<K: Kernel>(&self, slot: u32) -> i64 {
        let row = self.rows.wide(slot);
        // SAFETY: a kernel is only used where it can run.
        unsafe {
            if L2 {
                K::wide_distance(row, self.vector)
            } else {
                -K::wide_dot(row, self.vector)
            }
        }
    }

    #[inline(always)]
    fn prefetch(&self, slot: u32) {
        prefetch(&self.rows.wide, slot as usize * self.rows.wide_lanes);
    }
}

impl<'a, const L2: bool> SlotSpace<'a> for LargeSpace<'a, L2> {
    #[inline(always)]
    fn of(rows: &'a Rows, slot: u32) -> Self {
        LargeSpace {
            rows,
            vector: rows.wide(slot),
        }
    }
}

/// Small rows and a vector with larger components.
#[derive(Clone, Copy)]
pub struct MixedSpace<'a> {
    rows: &'a Rows,
    vector: &'a [i32],
}

impl Space for MixedSpace<'_> {
    fn key<K: Kernel>(&self, slot: u32) -> i64 {
        let row = self.rows.narrow(slot).iter().flat_map(|lane| &lane.0);
        let pairs = row
            .zip(self.vector)
            .map(|(x, y)| (i64::from(*x), i64::from(*y)));
        if self.rows.metric == Metric::L2 {
            pairs.map(|(x, y)| (x - y) * (x - y)).sum()
        } else {
            -pairs.map(|(x, y)| x * y).sum::<i64>()
        }
    }

    fn prefetch(&self, slot: u32) {
        prefetch(&self.rows.narrow, slot as usize * self.rows.narrow_lanes);
    }
}

/// Runs generic code with the space that fits the rows and the query.
macro_rules! with_space {
    ($rows:expr, $query:expr, $space:ident => $body:expr) => {
        match $crate::rows::space_of($rows, $query) {
            $crate::rows::AnySpace::SmallL2($space) => $body,
            $crate::rows::AnySpace::SmallDot($space) => $body,
            $crate::rows::AnySpace::Unit($space) => $body,
            $crate::rows::AnySpace::LargeL2($space) => $body,
            $crate::rows::AnySpace::LargeDot($space) => $body,
            $crate::rows::AnySpace::Mixed($space) => $body,
        }
    };
}
pub(crate) use with_space;

/// Runs generic code with the `SlotSpace` that fits the rows.
macro_rules! with_slot_space {
    ($rows:expr, $Space:ident => $body:expr) => {{
        use $crate::points::Metric;
        use $crate::rows::{LargeSpace, Shape, SmallSpace, UnitSpace};
        match ($rows.shape, $rows.metric) {
            (Shape::Small, Metric::L2) => {
                type $Space<'a> = SmallSpace<'a, true>;
                $body
            }
            (Shape::Small, _) => {
                type $Space<'a> = SmallSpace<'a, false>;
                $body
            }
            (Shape::Unit, _) => {
                type $Space<'a> = UnitSpace<'a>;
                $body
            }
            (Shape::Large, Metric::L2) => {
                type $Space<'a> = LargeSpace<'a, true>;
                $body
            }
            (Shape::Large, _) => {
                type $Space<'a> = LargeSpace<'a, false>;
                $body
            }
        }
    }};
}
pub(crate) use with_slot_space;

pub enum AnySpace<'a> {
    SmallL2(SmallSpace<'a, true>),
    SmallDot(SmallSpace<'a, false>),
    Unit(UnitSpace<'a>),
    LargeL2(LargeSpace<'a, true>),
    LargeDot(LargeSpace<'a, false>),
    Mixed(MixedSpace<'a>),
}

pub fn space_of<'a>(rows: &'a Rows, query: &'a Query) -> AnySpace<'a> {
    let is_l2 = rows.metric == Metric::L2;
    match rows.shape {
        Shape::Small if !query.is_small => AnySpace::Mixed(MixedSpace {
            rows,
            vector: &query.components,
        }),
        Shape::Small if is_l2 => AnySpace::SmallL2(SmallSpace {
            rows,
            vector: &query.narrow,
        }),
        Shape::Small => AnySpace::SmallDot(SmallSpace {
            rows,
            vector: &query.narrow,
        }),
        Shape::Unit => AnySpace::Unit(UnitSpace {
            rows,
            narrow: &query.narrow,
            rest: &query.rest,
        }),
        Shape::Large if is_l2 => AnySpace::LargeL2(LargeSpace {
            rows,
            vector: &query.wide,
        }),
        Shape::Large => AnySpace::LargeDot(LargeSpace {
            rows,
            vector: &query.wide,
        }),
    }
}
