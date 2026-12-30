//! A dictionary filled through the two-int64 ABI can keep its insertion
//! order as pairs of words. Consecutive keys need no index. The first
//! gap or reinsertion builds a keyed index. A read that needs actual
//! Values materializes the ordinary entries once. From then on writes
//! use those entries, so any observed slot numbers keep their meaning.

use super::*;

type Slot = Option<(i64, i64)>;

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
        let mixed = (key as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        ((mixed >> 50) as usize) & (self.0.len() - 1)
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

#[derive(Debug)]
pub(super) struct Words<T> {
    first: i64,
    slots: Vec<Slot>,
    index: Option<HashTable<(i64, usize)>>,
    hints: Option<WordHints>,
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
            hints: self.hints.clone(),
            len: self.len,
            build: self.build,
            values: OnceLock::new(),
        }
    }
}

impl<T> Words<T> {
    #[cfg(test)]
    pub(super) fn is_dense(&self) -> bool {
        self.index.is_none()
    }

    #[cfg(test)]
    pub(super) fn has_hints(&self) -> bool {
        self.hints.is_some()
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
        if let Some(hints) = &mut self.hints {
            hints.0.fill(0);
        }
        self.slots.clear();
        self.len = 0;
        self.values.take();
        if let Some(index) = &mut self.index {
            index.clear();
        }
    }

    #[inline(always)]
    pub(super) fn cached(&self, key: i64) -> Option<Option<i64>> {
        self.hints.as_ref()?.lookup(key)
    }

    #[inline]
    fn get(&self, key: i64) -> Option<i64> {
        let slot = if let Some(index) = &self.index {
            if let Some(result) = self.cached(key) {
                return result;
            }
            let hash = hash_i64(key);
            let Some(&(_, slot)) = index.find(hash, |&(k, _)| k == key) else {
                remember_missed_i64(key, hash);
                return None;
            };
            slot
        } else {
            usize::try_from(key.wrapping_sub(self.first)).ok()?
        };
        self.slots.get(slot)?.map(|(_, value)| value)
    }

    fn indexed(&mut self) -> &mut HashTable<(i64, usize)> {
        self.index.get_or_insert_with(|| {
            let mut index = HashTable::with_capacity(self.len);
            self.hints = WordHints::build(&self.slots);
            for (pos, slot) in self.slots.iter().enumerate() {
                if let Some((key, _)) = slot {
                    index.insert_unique(hash_i64(*key), (*key, pos), |&(k, _)| hash_i64(k));
                }
            }
            index
        })
    }

    fn set(&mut self, key: i64, value: i64) {
        let end = self.slots.len();
        if self.index.is_none() {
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
        let hash = hash_i64_after_miss(key);
        let entry = self
            .indexed()
            .entry(hash, |&(k, _)| k == key, |&(k, _)| hash_i64(k));
        let slot = entry.or_insert((key, end)).get().1;
        if slot == end {
            self.slots.push(Some((key, value)));
            self.len += 1;
        } else {
            self.slots[slot] = Some((key, value));
        }
        if end >= u16::MAX as usize && slot == end {
            self.hints = None;
        } else if let Some(hints) = &mut self.hints {
            if hints.0.len() < WordHints::MAX && self.slots.len() > hints.0.len() / 4 {
                self.hints = WordHints::build(&self.slots);
            } else {
                hints.record(key, value);
            }
        } else if end == 255 && slot == end {
            self.hints = WordHints::build(&self.slots);
        }
    }

    fn discard(&mut self, key: i64) {
        let pos = if let Some(index) = &mut self.index {
            let Ok(entry) = index.find_entry(hash_i64(key), |&(k, _)| k == key) else {
                return;
            };
            let ((_, slot), _) = entry.remove();
            slot
        } else if let Ok(pos) = usize::try_from(key.wrapping_sub(self.first)) {
            pos
        } else {
            return;
        };
        if self.slots.get_mut(pos).and_then(Option::take).is_none() {
            return;
        }
        if let Some(hints) = &mut self.hints {
            hints.discard(key);
        }
        self.len -= 1;
        if self.len == 0 {
            self.clear();
        } else if self.len < self.slots.len() - self.len {
            self.slots.retain(Option::is_some);
            self.index = None;
            self.indexed();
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
                index: None,
                hints: None,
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
