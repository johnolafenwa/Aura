//! A dictionary filled through the two-int64 ABI can keep its insertion
//! order as pairs of words. Consecutive keys need no index. The first
//! gap or reinsertion builds a keyed index. A read that needs actual
//! Values materializes the ordinary entries once. From then on writes
//! use those entries, so any observed slot numbers keep their meaning.

use super::*;

type Slot = Option<(i64, i64)>;

#[derive(Debug)]
pub(super) struct Words<T> {
    first: i64,
    slots: Vec<Slot>,
    index: Option<HashTable<(i64, usize)>>,
    hints: Option<SlotHints>,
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
        // Keep the hint buffer. A hit still needs a live slot with the full key.
        self.slots.clear();
        self.len = 0;
        self.values.take();
        if let Some(index) = &mut self.index {
            index.clear();
        }
    }

    #[inline]
    fn get(&self, key: i64) -> Option<i64> {
        let slot = if let Some(index) = &self.index {
            if let Some(pos) = self
                .hints
                .as_ref()
                .and_then(|hints| hints.candidate(key as u64))
            {
                if let Some(Some((candidate, value))) = self.slots.get(pos) {
                    if *candidate == key {
                        return Some(*value);
                    }
                }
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
            self.hints = (256..=u16::MAX as usize)
                .contains(&self.slots.len())
                .then(SlotHints::empty);
            for (pos, slot) in self.slots.iter().enumerate() {
                if let Some((key, _)) = slot {
                    index.insert_unique(hash_i64(*key), (*key, pos), |&(k, _)| hash_i64(k));
                    if let Some(hints) = &mut self.hints {
                        hints.remember(*key as u64, pos);
                    }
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
            if end >= u16::MAX as usize {
                self.hints = None;
            } else if let Some(hints) = &mut self.hints {
                hints.remember(key as u64, end);
            } else if end == 255 {
                let mut hints = SlotHints::empty();
                for (pos, slot) in self.slots.iter().enumerate() {
                    if let Some((k, _)) = slot {
                        hints.remember(*k as u64, pos);
                    }
                }
                self.hints = Some(hints);
            }
        } else {
            self.slots[slot] = Some((key, value));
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
