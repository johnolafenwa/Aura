//! A dictionary populated through string keys and int64 stores can keep
//! the key and the word in one hash bucket. A counter update then needs
//! only that bucket. Generic reads recover ordinary entries in insertion
//! order. Once a slot has been observed, writes keep those slot numbers.

use super::*;
use crate::text::Text;

#[derive(Clone, Debug)]
struct Entry {
    key: Text,
    value: i64,
    order: usize,
}

#[derive(Debug)]
pub(super) struct TextWords<T> {
    table: HashTable<Entry>,
    next: usize,
    build: fn(&HashTable<Entry>, usize) -> Eager<T>,
    values: OnceLock<Eager<T>>,
}

impl<T> Clone for TextWords<T> {
    fn clone(&self) -> Self {
        Self {
            table: self.table.clone(),
            next: self.next,
            build: self.build,
            values: OnceLock::new(),
        }
    }
}

impl<T> TextWords<T> {
    pub(super) fn len(&self) -> usize {
        self.table.len()
    }

    pub(super) fn realized(&self) -> &Eager<T> {
        self.values
            .get_or_init(|| (self.build)(&self.table, self.next))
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
        let entry = self.table.entry(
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
                    order: self.next,
                });
                self.next += 1;
            }
        }
    }

    fn remove(&mut self, key: &str) -> Option<i64> {
        let slot = self
            .table
            .find_entry(hash_str(key), |e| e.key.as_str() == key)
            .ok()?;
        let (entry, _) = slot.remove();
        // Bound the space needed to recover insertion order after churn.
        if self.next > 2 * self.len() + 64 {
            let mut order = Vec::with_capacity(self.next);
            order.resize_with(self.next, || None);
            for e in self.table.iter_mut() {
                let index = e.order;
                order[index] = Some(e);
            }
            for (index, e) in order.into_iter().flatten().enumerate() {
                e.order = index;
            }
            self.next = self.len();
        }
        Some(entry.value)
    }
}

fn materialize(table: &HashTable<Entry>, next: usize) -> Eager<(Value, Value)> {
    let mut order = vec![None; next];
    for e in table.iter() {
        order[e.order] = Some(e);
    }
    order
        .into_iter()
        .flatten()
        .map(|e| {
            (
                Value::String(e.key.clone()),
                Value::Int(IntegerValue::from_i64(e.value)),
            )
        })
        .collect::<DictEntries>()
        .into_eager()
}

impl DictEntries {
    /// The outer option distinguishes a generic dictionary from a miss.
    #[inline]
    pub(crate) fn text_word(&self, key: &str) -> Option<Option<&i64>> {
        let Storage::TextWords(words) = &self.storage else {
            return None;
        };
        Some(
            words
                .table
                .find(hash_str(key), |e| e.key.as_str() == key)
                .map(|e| &e.value),
        )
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
        Some(
            words
                .table
                .find_mut(hash_str(key), |e| e.key.as_str() == key)
                .map(|e| &mut e.value),
        )
    }

    pub(crate) fn set_text_word(&mut self, key: impl AsRef<str> + Into<Text>, value: i64) {
        if matches!(&self.storage, Storage::Small(s) if s.capacity() == 0) {
            self.storage = Storage::TextWords(EntriesArc::new(TextWords {
                table: HashTable::new(),
                next: 0,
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
