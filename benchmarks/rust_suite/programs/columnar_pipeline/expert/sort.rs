//! Sorting row numbers by columns.
//!
//! The keys of a row are packed into one integer above its row number, as far
//! as they fit, so most comparisons are of two integers.

use std::cmp::Ordering;

use crate::eval::BLOCK_ROWS;
use crate::keys::whole;
use crate::plan::Key;
use crate::value::{Column, Data, Rows, Type, Values, Vector};

/// Compares two rows of a vector. Nulls come first.
pub fn compare_rows(vector: &Vector, a: usize, b: usize) -> Ordering {
    match (vector.is_valid(a), vector.is_valid(b)) {
        (true, true) => match &vector.values {
            Values::Int(v) => v.get(a).cmp(&v.get(b)),
            Values::Bool(v) => v.get(a).cmp(&v.get(b)),
            Values::Float(v) => v.get(a).partial_cmp(&v.get(b)).unwrap_or(Ordering::Equal),
            Values::Str(v) => v.get(a).cmp(v.get(b)),
        },
        (a, b) => a.cmp(&b),
    }
}

/// How the values of a key become ranks that order like them. 0 is null.
enum Ranks {
    /// The distance from the smallest value.
    Int {
        low: i64,
    },
    Bool,
    Float,
    /// The ranks of a dictionary's entries.
    Entries(Vec<u32>),
    /// Only the first bytes, so equal ranks tell nothing. When entries of a
    /// dictionary are picked, this has the ranks of those.
    TextStart {
        bytes: u32,
        entries: Option<Vec<u128>>,
    },
}

struct RankedKey<'a> {
    column: &'a Column,
    descending: bool,
    bits: u32,
    ranks: Ranks,
}

impl<'a> RankedKey<'a> {
    /// Plans the ranks of a key, or gives `None` when they need more than
    /// `free` bits.
    fn new(column: &'a Column, rows: usize, descending: bool, free: u32) -> Option<Self> {
        let width = |largest_rank: u128| 128 - largest_rank.leading_zeros();
        let (bits, ranks) = match column.ty() {
            Type::Bool => (2, Ranks::Bool),
            Type::Float => (64, Ranks::Float),
            Type::Str => match entry_ranks(column, rows) {
                Some((ranks, largest)) => (width(u128::from(largest)), Ranks::Entries(ranks)),
                None => {
                    // One more bit is above the text for those that are not
                    // null.
                    let bytes = (free.saturating_sub(1) / 8).min(15);
                    if bytes == 0 {
                        return None;
                    }
                    let entries = start_ranks(column, rows, bytes);
                    (8 * bytes + 1, Ranks::TextStart { bytes, entries })
                }
            },
            _ => {
                let (low, high) = range(column, rows);
                let span = high.wrapping_sub(low) as u64;
                (width(u128::from(span) + 1), Ranks::Int { low })
            }
        };
        (bits <= free).then_some(RankedKey {
            column,
            descending,
            bits,
            ranks,
        })
    }

    fn is_exact(&self) -> bool {
        !matches!(self.ranks, Ranks::TextStart { .. })
    }

    /// Puts the ranks of a block of rows below what `packed` has.
    fn pack(&self, start: usize, packed: &mut [u128]) {
        let rows = Rows::Range {
            start,
            count: packed.len(),
        };
        if let (Ranks::Entries(ranks), Some(picked)) = (&self.ranks, &self.column.picked) {
            let entries = &picked.rows[start..start + packed.len()];
            return self.put(packed, |index| u128::from(ranks[entries[index] as usize]));
        }
        if let (
            Ranks::TextStart {
                entries: Some(ranks),
                ..
            },
            Some(picked),
        ) = (&self.ranks, &self.column.picked)
        {
            let entries = &picked.rows[start..start + packed.len()];
            // A row without an entry is null.
            return self.put(packed, |index| {
                ranks.get(entries[index] as usize).copied().unwrap_or(0)
            });
        }
        let vector = self.column.read(rows);
        let rank = |rank: u128, index: usize| if vector.is_valid(index) { rank } else { 0 };
        match (&self.ranks, &vector.values) {
            (Ranks::Int { low }, Values::Int(values)) => self.put(packed, |index| {
                rank(
                    u128::from(values.get(index).wrapping_sub(*low) as u64) + 1,
                    index,
                )
            }),
            (Ranks::Bool, Values::Bool(values)) => {
                self.put(packed, |index| {
                    rank(u128::from(values.get(index)) + 1, index)
                });
            }
            (Ranks::Float, Values::Float(values)) => self.put(packed, |index| {
                // The bits of finite floats in the order of their values.
                let bits = (values.get(index) + 0.0).to_bits() as i64;
                let ordered = bits ^ ((bits >> 63) as u64 >> 1) as i64;
                rank(u128::from(ordered as u64 ^ 1 << 63) + 1, index)
            }),
            (Ranks::TextStart { bytes, .. }, Values::Str(values)) => {
                self.put(packed, |index| {
                    rank(start_rank(values.get(index), *bytes), index)
                });
            }
            _ => unreachable!("the ranks are made for the type"),
        }
    }

    #[inline(always)]
    fn put(&self, packed: &mut [u128], rank: impl Fn(usize) -> u128) {
        let flip = if self.descending {
            (1u128 << self.bits) - 1
        } else {
            0
        };
        for (index, packed) in packed.iter_mut().enumerate() {
            *packed = *packed << self.bits | (rank(index) ^ flip);
        }
    }
}

/// The first 16 bytes of a text as an integer, with zeros behind a shorter one.
#[inline(always)]
fn text_start(text: &str) -> u128 {
    let bytes = text.as_bytes();
    let length = bytes.len();
    if let Some(first) = bytes.first_chunk() {
        return u128::from_be_bytes(*first);
    }
    if let (Some(first), Some(last)) = (bytes.first_chunk(), bytes.last_chunk()) {
        // The last 8 bytes may overlap the first.
        let (first, last) = (u64::from_be_bytes(*first), u64::from_be_bytes(*last));
        return u128::from(first) << 64 | u128::from(last) << (8 * (16 - length));
    }
    let mut start = [0; 16];
    start[..length].copy_from_slice(bytes);
    u128::from_be_bytes(start)
}

/// The rank that the first bytes of a text give.
#[inline(always)]
fn start_rank(text: &str, bytes: u32) -> u128 {
    1 << (8 * bytes) | text_start(text) >> (128 - 8 * bytes)
}

/// `start_rank` for each entry of a dictionary that has fewer than the rows.
/// The entries lie one after the other, and those of the rows do not.
fn start_ranks(column: &Column, rows: usize, bytes: u32) -> Option<Vec<u128>> {
    let picked = column.picked.as_ref()?;
    match &column.block.data {
        Data::Str(texts) if column.block.valid.is_none() && texts.spans().len() <= rows => {
            debug_assert!(picked.rows.len() >= rows);
            Some(
                texts
                    .spans()
                    .iter()
                    .map(|text| start_rank(text, bytes))
                    .collect(),
            )
        }
        _ => None,
    }
}

fn range(column: &Column, rows: usize) -> (i64, i64) {
    let (mut low, mut high) = (i64::MAX, i64::MIN);
    for start in (0..rows).step_by(BLOCK_ROWS) {
        let count = BLOCK_ROWS.min(rows - start);
        let vector = column.read(Rows::Range { start, count });
        for index in (0..count).filter(|index| vector.is_valid(*index)) {
            let value = vector.ints().get(index);
            (low, high) = (low.min(value), high.max(value));
        }
    }
    if low <= high {
        (low, high)
    } else {
        (0, 0)
    }
}

/// The rank of each entry of a dictionary, from 1, and the largest. Gives
/// `None` when that does not pay.
fn entry_ranks(column: &Column, rows: usize) -> Option<(Vec<u32>, u32)> {
    let picked = column.picked.as_ref()?;
    let entries = column.block.len();
    if picked.has_missing || entries == 0 || entries >= rows / 4 {
        return None;
    }
    let entry_column = Column {
        block: column.block.clone(),
        picked: None,
    };
    let vector = whole(&entry_column, entries);
    let mut order: Vec<usize> = (0..entries).collect();
    order.sort_unstable_by(|a, b| compare_rows(&vector, *a, *b));
    let mut ranks = vec![0; entries];
    let mut rank = 1;
    for (position, &entry) in order.iter().enumerate() {
        if position > 0 && compare_rows(&vector, order[position - 1], entry).is_ne() {
            rank += 1;
        }
        ranks[entry] = rank;
    }
    Some((ranks, rank))
}

/// The order of the rows by the groups, if there are some, and then by the
/// keys. Equal rows keep their order. With a limit, only that many are given.
pub fn sort_rows(
    columns: &[Column],
    rows: usize,
    groups: Option<(&[u32], usize)>,
    keys: &[Key],
    limit: Option<usize>,
) -> Vec<u32> {
    let limit = limit.unwrap_or(rows).min(rows);
    if limit == 0 {
        return Vec::new();
    }
    let row_bits = usize::BITS - rows.leading_zeros();
    let mut free = 128 - row_bits;
    if let Some((_, count)) = groups {
        free -= usize::BITS - count.leading_zeros();
    }
    let mut ranked = Vec::new();
    // The keys from here on are not settled by the integers.
    let mut open = keys;
    while let [key, rest @ ..] = open {
        let column = &columns[key.column];
        let Some(next) = RankedKey::new(column, rows, key.descending, free) else {
            break;
        };
        free -= next.bits;
        let is_exact = next.is_exact();
        ranked.push(next);
        if !is_exact {
            break;
        }
        open = rest;
    }
    let row_of = |packed: &u128| *packed as usize & ((1 << row_bits) - 1);
    let compare = |a: &u128, b: &u128| {
        if open.is_empty() {
            return a.cmp(b);
        }
        (a >> row_bits).cmp(&(b >> row_bits)).then_with(|| {
            let pair = [row_of(a) as u32, row_of(b) as u32];
            for key in open {
                let ordering = compare_rows(&columns[key.column].read(Rows::These(&pair)), 0, 1);
                if ordering.is_ne() {
                    return if key.descending {
                        ordering.reverse()
                    } else {
                        ordering
                    };
                }
            }
            a.cmp(b)
        })
    };

    // With a limit, only rows that may be among the first are kept. The bound
    // is the last of those at some earlier point.
    let most = if limit < rows / 4 {
        (2 * limit).max(4 * BLOCK_ROWS)
    } else {
        usize::MAX
    };
    let mut kept: Vec<u128> = Vec::with_capacity(rows.min(most.saturating_add(BLOCK_ROWS)));
    let mut bound = u128::MAX;
    let mut block = [0u128; BLOCK_ROWS];
    for start in (0..rows).step_by(BLOCK_ROWS) {
        let block = &mut block[..BLOCK_ROWS.min(rows - start)];
        match groups {
            None => block.fill(0),
            Some((of, _)) => {
                block
                    .iter_mut()
                    .zip(&of[start..])
                    .for_each(|(b, of)| *b = u128::from(*of));
            }
        }
        ranked.iter().for_each(|key| key.pack(start, block));
        for (packed, row) in block.iter().zip(start..) {
            if *packed <= bound {
                kept.push(packed << row_bits | row as u128);
            }
        }
        if kept.len() >= most {
            let (_, last, _) = kept.select_nth_unstable_by(limit - 1, compare);
            bound = *last >> row_bits;
            kept.truncate(limit);
        }
    }
    if limit < kept.len() {
        kept.select_nth_unstable_by(limit - 1, compare);
        kept.truncate(limit);
    }
    if open.is_empty() {
        kept.sort_unstable();
    } else {
        kept.sort_unstable_by(compare);
    }
    kept.iter().map(|packed| row_of(packed) as u32).collect()
}
