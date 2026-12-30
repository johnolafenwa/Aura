//! A dictionary populated through string keys and int64 stores can keep
//! the key and the word together. Small dictionaries use the same name
//! hints as ordinary entries. Larger dictionaries use one hash bucket
//! per counter. Generic reads recover ordinary entries in insertion
//! order. Once a slot has been observed, writes keep those slot numbers.

use super::*;
use crate::text::{ShortBytes, Text};

#[derive(Clone, Debug)]
struct Entry {
    key: Text,
    value: i64,
    order: usize,
}

#[derive(Clone, Debug)]
enum Buckets {
    Small(Small<(Text, i64)>),
    Large {
        table: HashTable<Entry>,
        next: usize,
    },
}

impl Small<(Text, i64)> {
    #[inline(always)]
    fn short_slot(&self, key: ShortBytes) -> Option<usize> {
        let index = self.first_name(key)?;
        self.entries
            .get(index)?
            .0
            .inline_has_short_bytes(key)?
            .then_some(index)
    }

    #[inline]
    fn counter_slot(&self, key: &str) -> Option<usize> {
        if let Some(short) = ShortBytes::of(key.as_bytes()) {
            if let Some(index) = self.short_slot(short) {
                return Some(index);
            }
        }
        self.entries
            .iter()
            .position(|(text, _)| text.as_str() == key)
    }
}

#[derive(Debug)]
pub(super) struct TextWords<T> {
    buckets: Buckets,
    build: fn(&Buckets) -> Eager<T>,
    values: OnceLock<Eager<T>>,
}

impl<T> Clone for TextWords<T> {
    fn clone(&self) -> Self {
        Self {
            buckets: self.buckets.clone(),
            build: self.build,
            values: OnceLock::new(),
        }
    }
}

impl<T> TextWords<T> {
    pub(super) fn len(&self) -> usize {
        match &self.buckets {
            Buckets::Small(small) => small.len(),
            Buckets::Large { table, .. } => table.len(),
        }
    }

    pub(super) fn realized(&self) -> &Eager<T> {
        self.values.get_or_init(|| (self.build)(&self.buckets))
    }

    fn unobserved_mut(entries: &mut EntriesArc<Self>) -> Option<&mut Self> {
        if entries.values.get().is_some() {
            return None;
        }
        // A reader of a snapshot can materialize it before the last
        // shared owner goes away. Check again after detaching.
        let words = EntriesArc::make_mut(entries);
        words.values.get_mut().is_none().then_some(words)
    }

    fn put(&mut self, key: impl AsRef<str> + Into<Text>, value: i64) {
        let text = key.as_ref();
        if let Buckets::Small(small) = &mut self.buckets {
            if let Some(slot) = small.counter_slot(text) {
                small.entries[slot].1 = value;
                return;
            }
            if small.len() < INDEX_THRESHOLD {
                let key = key.into();
                let slot = small.len();
                small.names[slot] = key.short_bytes().map_or(0, ShortBytes::hint_byte);
                small.entries.push((key, value));
                return;
            }
            let next = small.len();
            let mut table = HashTable::with_capacity(next * 2);
            for (order, (key, value)) in small.entries.drain(..).enumerate() {
                table.insert_unique(hash_str(key.as_str()), Entry { key, value, order }, |e| {
                    hash_str(e.key.as_str())
                });
            }
            self.buckets = Buckets::Large { table, next };
        }
        let Buckets::Large { table, next } = &mut self.buckets else {
            unreachable!()
        };
        let entry = table.entry(
            hash_str(text),
            |e| e.key.as_str() == text,
            |e| hash_str(e.key.as_str()),
        );
        match entry {
            hashbrown::hash_table::Entry::Occupied(mut slot) => slot.get_mut().value = value,
            hashbrown::hash_table::Entry::Vacant(slot) => {
                slot.insert(Entry {
                    key: key.into(),
                    value,
                    order: *next,
                });
                *next += 1;
            }
        }
    }

    fn remove(&mut self, key: &str) -> Option<i64> {
        let (table, next) = match &mut self.buckets {
            Buckets::Small(small) => {
                let slot = small.counter_slot(key)?;
                small.names.copy_within(slot + 1.., slot);
                return Some(small.entries.remove(slot).1);
            }
            Buckets::Large { table, next } => (table, next),
        };
        let slot = table
            .find_entry(hash_str(key), |e| e.key.as_str() == key)
            .ok()?;
        let (entry, _) = slot.remove();
        // Bound the space needed to recover insertion order after churn.
        if *next > 2 * table.len() + 64 {
            let mut order = Vec::with_capacity(*next);
            order.resize_with(*next, || None);
            for e in table.iter_mut() {
                let index = e.order;
                order[index] = Some(e);
            }
            for (index, e) in order.into_iter().flatten().enumerate() {
                e.order = index;
            }
            *next = table.len();
        }
        Some(entry.value)
    }
}

fn materialize(buckets: &Buckets) -> Eager<(Value, Value)> {
    let pair = |key: &Text, value| {
        (
            Value::String(key.clone()),
            Value::Int(IntegerValue::from_i64(value)),
        )
    };
    let (table, next) = match buckets {
        Buckets::Small(small) => {
            return small
                .iter()
                .map(|(k, v)| pair(k, *v))
                .collect::<DictEntries>()
                .into_eager()
        }
        Buckets::Large { table, next } => (table, *next),
    };
    let mut order = vec![None; next];
    for e in table.iter() {
        order[e.order] = Some(e);
    }
    order
        .into_iter()
        .flatten()
        .map(|e| pair(&e.key, e.value))
        .collect::<DictEntries>()
        .into_eager()
}

impl DictEntries {
    /// A leaf read cannot allocate or invoke user code. A hint collision
    /// or another representation takes the full lookup.
    #[inline(always)]
    pub(crate) fn inline_text_word(&self, key: &Text) -> Option<i64> {
        let Storage::TextWords(words) = &self.storage else {
            return None;
        };
        let Buckets::Small(small) = &words.buckets else {
            return None;
        };
        let slot = small.short_slot(key.inline_short_bytes()?)?;
        Some(small.entries.get(slot)?.1)
    }

    /// The outer option distinguishes a generic dictionary from a miss.
    #[inline]
    pub(crate) fn text_word(&self, key: &str) -> Option<Option<&i64>> {
        let Storage::TextWords(words) = &self.storage else {
            return None;
        };
        Some(match &words.buckets {
            Buckets::Small(small) => small.counter_slot(key).map(|i| &small.entries[i].1),
            Buckets::Large { table, .. } => table
                .find(hash_str(key), |e| e.key.as_str() == key)
                .map(|e| &e.value),
        })
    }

    #[inline]
    pub(crate) fn get_text_word(&self, key: &str) -> Option<Option<i64>> {
        self.text_word(key).map(|v| v.copied())
    }

    #[inline]
    pub(crate) fn text_word_mut(&mut self, key: &str) -> Option<Option<&mut i64>> {
        let Storage::TextWords(words) = &mut self.storage else {
            return None;
        };
        let words = TextWords::unobserved_mut(words)?;
        Some(match &mut words.buckets {
            Buckets::Small(small) => small.counter_slot(key).map(|i| &mut small.entries[i].1),
            Buckets::Large { table, .. } => table
                .find_mut(hash_str(key), |e| e.key.as_str() == key)
                .map(|e| &mut e.value),
        })
    }

    pub(crate) fn set_text_word(&mut self, key: impl AsRef<str> + Into<Text>, value: i64) {
        if matches!(&self.storage, Storage::Small(s) if s.capacity() == 0) {
            self.storage = Storage::TextWords(EntriesArc::new(TextWords {
                buckets: Buckets::Small(Small::default()),
                build: materialize,
                values: OnceLock::new(),
            }));
        }
        if let Storage::TextWords(map) = &mut self.storage {
            if let Some(words) = TextWords::unobserved_mut(map) {
                words.put(key, value);
                return;
            }
        }
        self.insert_str(key.as_ref(), Value::Int(IntegerValue::from_i64(value)));
    }

    pub(crate) fn take_text_word(&mut self, key: &str) -> Option<Option<i64>> {
        let Storage::TextWords(words) = &mut self.storage else {
            return None;
        };
        Some(TextWords::unobserved_mut(words)?.remove(key))
    }
}
