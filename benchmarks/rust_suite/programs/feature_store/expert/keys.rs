//! Keys of entities and events: whether one came before, their order, and rows by key
//! and time.

use crate::texts;
use crate::value::Type;
use hashbrown::{DefaultHashBuilder, HashMap};

const NONE: u32 = u32::MAX;

/// The keys that a source has stored, as bits. Keys that are close to each other share
/// a block.
#[derive(Default)]
pub struct KeySet {
    blocks: HashMap<i64, usize>,
    bits: Vec<[u64; 8]>,
    /// The block that was used last.
    last: Option<(i64, usize)>,
}

impl KeySet {
    /// Adds a key, and tells if it is a new one.
    #[inline]
    pub fn insert(&mut self, key: i64) -> bool {
        let block = key >> 9;
        let place = match self.last {
            Some((last, place)) if last == block => place,
            _ => {
                let next = self.bits.len();
                let place = *self.blocks.entry(block).or_insert(next);
                if place == next {
                    self.bits.push([0; 8]);
                }
                self.last = Some((block, place));
                place
            }
        };
        let word = &mut self.bits[place][(key >> 6 & 7) as usize];
        let bit = 1 << (key & 63);
        let is_new = *word & bit == 0;
        *word |= bit;
        is_new
    }
}

enum Lookup {
    /// The ranks of the keys from `least` on.
    Table {
        least: i64,
        ranks: Vec<u32>,
    },
    Hashed(HashMap<i64, u32, DefaultHashBuilder>),
}

/// The different keys of some rows, and the place of each in ascending order.
pub struct Ranks {
    pub keys: Vec<i64>,
    lookup: Lookup,
}

fn sort_keys(keys: &mut [i64], kind: Type) {
    match kind {
        Type::Str => keys.sort_unstable_by_key(|&key| texts::text(key)),
        _ => keys.sort_unstable(),
    }
}

impl Ranks {
    pub fn new(rows: &[i64], kind: Type) -> Self {
        let least = rows.iter().copied().min().unwrap_or(0);
        let largest = rows.iter().copied().max().unwrap_or(0);
        let span = (largest - least) as usize;
        if span > rows.len() * 8 + (1 << 16) {
            return Self::hashed(rows, kind);
        }
        let mut ranks = vec![NONE; span + 1];
        for &key in rows {
            ranks[(key - least) as usize] = 0;
        }
        let places = ranks.iter().enumerate();
        let mut keys: Vec<i64> = places
            .filter(|&(_, &rank)| rank != NONE)
            .map(|(place, _)| least + place as i64)
            .collect();
        if kind == Type::Str {
            sort_keys(&mut keys, kind);
        }
        for (rank, &key) in keys.iter().enumerate() {
            ranks[(key - least) as usize] = rank as u32;
        }
        Ranks {
            keys,
            lookup: Lookup::Table { least, ranks },
        }
    }

    fn hashed(rows: &[i64], kind: Type) -> Self {
        let mut ranks: HashMap<i64, u32, DefaultHashBuilder> = HashMap::default();
        let mut keys = Vec::new();
        for &key in rows {
            if ranks.insert(key, 0).is_none() {
                keys.push(key);
            }
        }
        sort_keys(&mut keys, kind);
        for (rank, key) in keys.iter().enumerate() {
            ranks.insert(*key, rank as u32);
        }
        Ranks {
            keys,
            lookup: Lookup::Hashed(ranks),
        }
    }

    /// The rank of a key, when it is there.
    #[inline]
    pub fn find(&self, key: i64) -> Option<usize> {
        let rank = match &self.lookup {
            Lookup::Table { least, ranks } => *ranks.get(key.wrapping_sub(*least) as usize)?,
            Lookup::Hashed(ranks) => *ranks.get(&key)?,
        };
        (rank != NONE).then_some(rank as usize)
    }

    /// The rank of a key that is there.
    #[inline]
    pub fn rank(&self, key: i64) -> u32 {
        match &self.lookup {
            Lookup::Table { least, ranks } => ranks[(key - least) as usize],
            Lookup::Hashed(ranks) => ranks[&key],
        }
    }
}

/// Rows by key and then by time.
pub struct Ordered {
    pub ranks: Ranks,
    pub rows: Vec<u32>,
    pub times: Vec<i64>,
    /// The rows of the key with rank `k` are those from `starts[k]` up to `starts[k + 1]`.
    pub starts: Vec<u32>,
}

/// Orders some rows by key and time. Rows with the same of both stay in their order.
pub fn order_by_key(keys: &[i64], kind: Type, times: &[i64], chosen: &[u32]) -> Ordered {
    let chosen_keys: Vec<i64> = chosen.iter().map(|&row| keys[row as usize]).collect();
    let ranks = Ranks::new(&chosen_keys, kind);
    let of_rows: Vec<u32> = chosen_keys.iter().map(|&key| ranks.rank(key)).collect();
    let mut starts = vec![0u32; ranks.keys.len() + 1];
    for &rank in &of_rows {
        starts[rank as usize + 1] += 1;
    }
    let mut sum = 0;
    for start in &mut starts {
        sum += *start;
        *start = sum;
    }
    let mut next = starts.clone();
    let mut sorted: Vec<(i64, u32)> = vec![(0, 0); chosen.len()];
    for (&row, &rank) in chosen.iter().zip(&of_rows) {
        let place = &mut next[rank as usize];
        sorted[*place as usize] = (times[row as usize], row);
        *place += 1;
    }
    for range in starts.windows(2) {
        sort_by_time(&mut sorted[range[0] as usize..range[1] as usize]);
    }
    Ordered {
        ranks,
        rows: sorted.iter().map(|&(_, row)| row).collect(),
        times: sorted.iter().map(|&(time, _)| time).collect(),
        starts,
    }
}

/// Sorts rows that are nearly in order.
fn sort_by_time(rows: &mut [(i64, u32)]) {
    let mut moves = 0;
    for end in 1..rows.len() {
        let row = rows[end];
        let mut place = end;
        while place > 0 && rows[place - 1].0 > row.0 {
            rows[place] = rows[place - 1];
            place -= 1;
        }
        rows[place] = row;
        moves += end - place;
        if moves > rows.len() * 8 + 64 {
            return rows.sort_by_key(|&(time, _)| time);
        }
    }
}
