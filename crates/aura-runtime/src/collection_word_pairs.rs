//! A dictionary filled through the two-int64 ABI can keep its insertion
//! order as pairs of words. Consecutive keys need no index. The first
//! gap or reinsertion builds an index. Small sparse pairs fit in a
//! bounded table. Other pairs use the keyed index. A read that needs actual
//! Values materializes the ordinary entries once. From then on writes
//! use those entries, so any observed slot numbers keep their meaning.

use super::*;

type Slot = Option<(i64, i64)>;

/// A starting slot in either of the power-of-two tables below.
#[inline(always)]
fn first_bucket(key: i64, size: usize) -> usize {
    let mixed = (key as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed >> 50) as usize) & (size - 1)
}

/// One exact pair per bucket, for nonnegative keys below i32::MAX
/// and signed 32-bit values. A collision or an unrepresentable value
/// sets MORE until the next clear or rebuild. Only a bucket without MORE
/// can establish a miss. The keyed index remains authoritative.
#[derive(Debug, Clone)]
struct WordHints(Box<[u64]>);

impl WordHints {
    const MORE: u64 = 1 << 31;
    const KEY: u64 = Self::MORE - 1;
    const MAX: usize = 1 << 14;

    fn build(slots: &[Slot]) -> Option<Self> {
        if !(256..=u16::MAX as usize).contains(&slots.len()) {
            return None;
        }
        let size = Self::MAX.min(4 * slots.len().next_power_of_two());
        let mut hints = Self(vec![0; size].into_boxed_slice());
        for &(key, value) in slots.iter().flatten() {
            hints.record(key, value);
        }
        Some(hints)
    }

    #[inline(always)]
    fn bucket(&self, key: i64) -> usize {
        first_bucket(key, self.0.len())
    }

    #[inline(always)]
    fn lookup(&self, key: i64) -> Option<Option<i64>> {
        if key as u64 >= Self::KEY {
            return None;
        }
        let entry = self.0[self.bucket(key)];
        if entry & Self::KEY == key as u64 + 1 {
            return Some(Some((entry as i64) >> 32));
        }
        (entry & Self::MORE == 0).then_some(None)
    }

    fn record(&mut self, key: i64, value: i64) {
        if key as u64 >= Self::KEY {
            return;
        }
        let bucket = self.bucket(key);
        let slot = &mut self.0[bucket];
        let Ok(small) = i32::try_from(value) else {
            // An update may have displaced the old cached value.
            *slot = Self::MORE;
            return;
        };
        let stored = key as u64 + 1;
        let more = if *slot != 0 && *slot & Self::KEY != stored {
            Self::MORE
        } else {
            *slot & Self::MORE
        };
        *slot = ((small as u64) << 32) | more | stored;
    }

    fn discard(&mut self, key: i64) {
        if (key as u64) < Self::KEY {
            let bucket = self.bucket(key);
            // Forget the bucket. A different key may still be live.
            self.0[bucket] = Self::MORE;
        }
    }
}

/// One word holds a nonnegative key plus one, the insertion position
/// and a signed 16-bit value. Zero marks an empty bucket. Deletion,
/// a wide pair or a probe beyond the fixed limit rebuilds the keyed
/// index from the ordered slots. There are no holes in a probe chain.
#[derive(Debug, Clone)]
struct PackedPairs(Box<[u64]>);

impl PackedPairs {
    const PROBES: usize = 16;
    const LIMIT: usize = WordHints::MAX / 2;

    fn build(slots: &[Slot]) -> Option<Self> {
        let size = (4 * slots.len().next_power_of_two()).min(WordHints::MAX);
        let mut pairs = Self(vec![0; size].into_boxed_slice());
        for (pos, &entry) in slots.iter().enumerate() {
            let (key, value) = entry?;
            pairs.set(key, value, pos)?;
        }
        Some(pairs)
    }

    /// The key's bucket or the first empty one. The same bound on
    /// insertion and search makes an exhausted search a definite miss.
    #[inline(always)]
    fn bucket(&self, key: i64) -> Option<usize> {
        if key as u64 >= WordHints::KEY {
            return None;
        }
        let first = first_bucket(key, self.0.len());
        for step in 0..Self::PROBES {
            let i = (first + step) & (self.0.len() - 1);
            let stored = self.0[i] as u32;
            if stored == 0 || stored == key as u32 + 1 {
                return Some(i);
            }
        }
        None
    }

    #[inline(always)]
    fn get(&self, key: i64) -> Option<i64> {
        let word = self.0[self.bucket(key)?];
        (word != 0).then_some((word as i64) >> 48)
    }

    fn set(&mut self, key: i64, value: i64, end: usize) -> Option<usize> {
        let small = i16::try_from(value).ok()?;
        let bucket = self.bucket(key)?;
        let old = self.0[bucket];
        let position = if old == 0 {
            if end >= Self::LIMIT {
                return None;
            }
            end
        } else {
            (old >> 32) as u16 as usize
        };
        self.0[bucket] = ((small as u64) << 48) | ((position as u64) << 32) | (key as u64 + 1);
        Some(position)
    }

    fn needs_growth(&self, len: usize) -> bool {
        self.0.len() < WordHints::MAX && len > self.0.len() / 4
    }
}

/// A keyed entry: where its pair is in insertion order, and the value
/// again, so a read of a large dict touches this table and nothing else.
#[derive(Debug, Clone, Copy)]
struct KeyedWord {
    key: i64,
    slot: usize,
    value: i64,
}

#[derive(Debug, Clone)]
enum WordIndex {
    Dense,
    Packed(PackedPairs),
    Hashed {
        table: HashTable<KeyedWord>,
        hints: Option<WordHints>,
    },
}

impl WordIndex {
    fn hashed(slots: &[Slot], len: usize) -> Self {
        let mut table = HashTable::with_capacity(len);
        for (pos, slot) in slots.iter().enumerate() {
            if let &Some((key, value)) = slot {
                let entry = KeyedWord {
                    key,
                    slot: pos,
                    value,
                };
                table.insert_unique(hash_i64(key), entry, |entry| hash_i64(entry.key));
            }
        }
        Self::Hashed {
            table,
            hints: WordHints::build(slots),
        }
    }
}

#[derive(Debug)]
pub(super) struct Words<T> {
    first: i64,
    slots: Vec<Slot>,
    index: WordIndex,
    len: usize,
    build: fn(&[Slot]) -> Eager<T>,
    values: OnceLock<Eager<T>>,
}

impl<T> Clone for Words<T> {
    fn clone(&self) -> Self {
        Self {
            first: self.first,
            slots: self.slots.clone(),
            index: self.index.clone(),
            len: self.len,
            build: self.build,
            values: OnceLock::new(),
        }
    }
}

impl<T> Words<T> {
    #[cfg(test)]
    pub(super) fn is_dense(&self) -> bool {
        matches!(self.index, WordIndex::Dense)
    }

    #[cfg(test)]
    pub(super) fn has_hints(&self) -> bool {
        matches!(self.index, WordIndex::Hashed { hints: Some(_), .. })
    }

    #[cfg(test)]
    pub(super) fn packed_pairs(&self) -> bool {
        matches!(self.index, WordIndex::Packed(_))
    }

    /// A reader can materialize the map and drop its last snapshot
    /// between the first test and the uniqueness check. Inspect the
    /// cache again under the exclusive borrow before changing any slot.
    pub(super) fn unobserved_mut(entries: &mut EntriesArc<Self>) -> Option<&mut Self> {
        if entries.values.get().is_some() {
            return None;
        }
        let words = EntriesArc::make_mut(entries);
        words.values.get_mut().is_none().then_some(words)
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn realized(&self) -> &Eager<T> {
        self.values.get_or_init(|| (self.build)(&self.slots))
    }

    pub(super) fn clear(&mut self) {
        self.slots.clear();
        self.len = 0;
        self.values.take();
        match &mut self.index {
            WordIndex::Dense => (),
            WordIndex::Packed(pairs) => pairs.0.fill(0),
            WordIndex::Hashed { table, hints } => {
                table.clear();
                if let Some(hints) = hints {
                    hints.0.fill(0);
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn cached(&self, key: i64) -> Option<Option<i64>> {
        let WordIndex::Hashed { hints, .. } = &self.index else {
            return None;
        };
        hints.as_ref()?.lookup(key)
    }

    #[inline]
    fn get(&self, key: i64) -> Option<i64> {
        let slot = match &self.index {
            WordIndex::Dense => usize::try_from(key.wrapping_sub(self.first)).ok()?,
            WordIndex::Packed(pairs) => return pairs.get(key),
            WordIndex::Hashed { table, hints } => {
                if let Some(result) = hints.as_ref().and_then(|hints| hints.lookup(key)) {
                    return result;
                }
                let hash = hash_i64(key);
                let Some(entry) = table.find(hash, |entry| entry.key == key) else {
                    remember_missed_i64(key, hash);
                    return None;
                };
                return Some(entry.value);
            }
        };
        self.slots.get(slot)?.map(|(_, value)| value)
    }

    fn set(&mut self, key: i64, value: i64) {
        let end = self.slots.len();
        if matches!(self.index, WordIndex::Dense) {
            if end == 0 {
                self.first = key;
            }
            // Wrapping distance also covers a run crossing i64::MAX.
            // Only a position already in the run or its exact end can
            // avoid the index. A hole inserts at the end in a new slot.
            let offset = key.wrapping_sub(self.first);
            if offset == end as i64 {
                self.slots.push(Some((key, value)));
                self.len += 1;
                return;
            }
            if let Some((_, old)) = usize::try_from(offset)
                .ok()
                .and_then(|i| self.slots.get_mut(i))
                .and_then(Option::as_mut)
            {
                *old = value;
                return;
            }
        }
        let store = |position: usize, slots: &mut Vec<Slot>, len: &mut usize| {
            if position == end {
                slots.push(Some((key, value)));
                *len += 1;
            } else {
                slots[position] = Some((key, value));
            }
        };
        if let WordIndex::Packed(pairs) = &mut self.index {
            if let Some(slot) = pairs.set(key, value, end) {
                let grow = slot == end && pairs.needs_growth(end + 1);
                store(slot, &mut self.slots, &mut self.len);
                if grow {
                    self.index = PackedPairs::build(&self.slots)
                        .map(WordIndex::Packed)
                        .unwrap_or_else(|| WordIndex::hashed(&self.slots, self.len));
                }
                return;
            }
        }
        if !matches!(self.index, WordIndex::Hashed { .. }) {
            self.index = WordIndex::hashed(&self.slots, self.len);
        }
        let WordIndex::Hashed { table, hints } = &mut self.index else {
            unreachable!("the sparse pairs have a keyed index")
        };
        let hash = hash_i64_after_miss(key);
        let entry = table.entry(hash, |entry| entry.key == key, |entry| hash_i64(entry.key));
        let new = KeyedWord {
            key,
            slot: end,
            value,
        };
        let mut entry = entry.or_insert(new);
        entry.get_mut().value = value;
        let slot = entry.get().slot;
        store(slot, &mut self.slots, &mut self.len);
        if end >= u16::MAX as usize && slot == end {
            *hints = None;
        } else if let Some(cache) = hints {
            if cache.0.len() < WordHints::MAX && self.slots.len() > cache.0.len() / 4 {
                *hints = WordHints::build(&self.slots);
            } else {
                cache.record(key, value);
            }
        } else if end == 255 && slot == end {
            if let Some(pairs) = PackedPairs::build(&self.slots) {
                self.index = WordIndex::Packed(pairs);
            } else {
                *hints = WordHints::build(&self.slots);
            }
        }
    }

    fn discard(&mut self, key: i64) {
        if matches!(self.index, WordIndex::Packed(_)) {
            self.index = WordIndex::hashed(&self.slots, self.len);
        }
        let pos = if let WordIndex::Hashed { table, .. } = &mut self.index {
            let Ok(entry) = table.find_entry(hash_i64(key), |entry| entry.key == key) else {
                return;
            };
            entry.remove().0.slot
        } else if let Ok(pos) = usize::try_from(key.wrapping_sub(self.first)) {
            pos
        } else {
            return;
        };
        if self.slots.get_mut(pos).and_then(Option::take).is_none() {
            return;
        }
        if let WordIndex::Hashed {
            hints: Some(hints), ..
        } = &mut self.index
        {
            hints.discard(key);
        }
        self.len -= 1;
        if self.len == 0 {
            self.clear();
        } else if self.len < self.slots.len() - self.len {
            self.slots.retain(Option::is_some);
            self.index = WordIndex::hashed(&self.slots, self.len);
        }
    }
}

fn materialize(slots: &[Slot]) -> Eager<(Value, Value)> {
    slots
        .iter()
        .flatten()
        .map(|&(k, v)| {
            (
                Value::Int(IntegerValue::from_i64(k)),
                Value::Int(IntegerValue::from_i64(v)),
            )
        })
        .collect::<DictEntries>()
        .into_eager()
}

impl DictEntries {
    /// The outer option distinguishes other representations from a miss.
    #[inline(always)]
    pub(crate) fn get_word_pair(&self, key: i64) -> Option<Option<i64>> {
        match &self.storage {
            Storage::Words(map) => Some(map.get(key)),
            _ => None,
        }
    }

    pub(crate) fn set_word_pair(&mut self, key: i64, value: i64) {
        if matches!(&self.storage, Storage::Small(s) if s.capacity() == 0) {
            self.storage = Storage::Words(EntriesArc::new(Words {
                first: key,
                slots: Vec::new(),
                index: WordIndex::Dense,
                len: 0,
                build: materialize,
                values: OnceLock::new(),
            }));
        }
        if let Storage::Words(map) = &mut self.storage {
            if let Some(words) = Words::unobserved_mut(map) {
                words.set(key, value);
                return;
            }
        }
        self.insert_i64(key, Value::Int(IntegerValue::from_i64(value)));
    }

    pub(crate) fn discard_word(&mut self, key: i64) {
        if let Storage::Words(map) = &mut self.storage {
            if let Some(words) = Words::unobserved_mut(map) {
                words.discard(key);
                return;
            }
        }
        self.remove_i64(key);
    }
}
