//! A dictionary populated through string keys and int64 stores can keep
//! the key and the word together. Small dictionaries use the same name
//! hints as ordinary entries. Larger dictionaries use one hash bucket
//! per counter. Generic reads recover ordinary entries in insertion
//! order. Once a slot has been observed, writes keep those slot numbers.

use super::*;
use crate::text::{ShortBytes, Text};

/// The insertion position shares a word with the length and discriminant.
/// Eighteen key bytes then fit beside the count in a 32-byte bucket on
/// a 64-bit host. A longer key owns its UTF-8 string. A position past
/// the compact range stays full width.
#[derive(Clone, Debug)]
enum OrderedKey {
    Short {
        bytes: [u8; 18],
        len: u8,
        order: u32,
    },
    Long {
        text: Box<str>,
        order: u32,
    },
    Wide(Box<(Text, usize)>),
}

#[derive(Clone, Debug)]
struct Entry {
    key: OrderedKey,
    value: i64,
}

impl Entry {
    fn new(key: impl AsRef<str> + Into<Text>, value: i64, order: usize) -> Self {
        let text = key.as_ref();
        let key = match u32::try_from(order) {
            Ok(order) if text.len() <= 18 => {
                let mut bytes = [0; 18];
                bytes[..text.len()].copy_from_slice(text.as_bytes());
                OrderedKey::Short {
                    bytes,
                    len: text.len() as u8,
                    order,
                }
            }
            Ok(order) => OrderedKey::Long {
                text: key.into().into_string().into_boxed_str(),
                order,
            },
            Err(_) => OrderedKey::Wide(Box::new((key.into(), order))),
        };
        Self { key, value }
    }

    #[inline(always)]
    fn bytes(&self) -> &[u8] {
        match &self.key {
            OrderedKey::Short { bytes, len, .. } => &bytes[..*len as usize],
            OrderedKey::Long { text, .. } => text.as_bytes(),
            OrderedKey::Wide(pair) => pair.0.as_bytes(),
        }
    }

    #[inline(always)]
    fn matches(&self, key: &str) -> bool {
        short_bytes_eq(self.bytes(), key.as_bytes())
    }

    fn hash(&self) -> u64 {
        let (k0, k1) = hash_keys();
        KeyedHasher::hash_bytes(k0, k1, self.bytes())
    }

    fn order(&self) -> usize {
        match &self.key {
            OrderedKey::Short { order, .. } | OrderedKey::Long { order, .. } => *order as usize,
            OrderedKey::Wide(pair) => pair.1,
        }
    }

    fn reorder(&mut self, index: usize) {
        // Removing gaps can only decrease each position.
        match &mut self.key {
            OrderedKey::Short { order, .. } | OrderedKey::Long { order, .. } => {
                *order = u32::try_from(index).expect("compaction only lowers positions");
            }
            OrderedKey::Wide(pair) => pair.1 = index,
        }
    }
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
                table.insert_unique(
                    hash_str(key.as_str()),
                    Entry::new(key, value, order),
                    Entry::hash,
                );
            }
            self.buckets = Buckets::Large { table, next };
        }
        let Buckets::Large { table, next } = &mut self.buckets else {
            unreachable!()
        };
        let entry = table.entry(hash_str(text), |e| e.matches(text), Entry::hash);
        match entry {
            hashbrown::hash_table::Entry::Occupied(mut slot) => slot.get_mut().value = value,
            hashbrown::hash_table::Entry::Vacant(slot) => {
                slot.insert(Entry::new(key, value, *next));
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
        let slot = table.find_entry(hash_str(key), |e| e.matches(key)).ok()?;
        let (entry, _) = slot.remove();
        // Bound the space needed to recover insertion order after churn.
        if *next > 2 * table.len() + 64 {
            let mut order = Vec::with_capacity(*next);
            order.resize_with(*next, || None);
            for e in table.iter_mut() {
                let index = e.order();
                order[index] = Some(e);
            }
            for (index, e) in order.into_iter().flatten().enumerate() {
                e.reorder(index);
            }
            *next = table.len();
        }
        Some(entry.value)
    }
}

fn materialize(buckets: &Buckets) -> Eager<(Value, Value)> {
    let pair = |key: Text, value| {
        (
            Value::String(key),
            Value::Int(IntegerValue::from_i64(value)),
        )
    };
    let (table, next) = match buckets {
        Buckets::Small(small) => {
            return small
                .iter()
                .map(|(k, v)| pair(k.clone(), *v))
                .collect::<DictEntries>()
                .into_eager()
        }
        Buckets::Large { table, next } => (table, *next),
    };
    let mut order = vec![None; next];
    for e in table.iter() {
        order[e.order()] = Some(e);
    }
    order
        .into_iter()
        .flatten()
        .map(|e| {
            pair(
                Text::from_utf8(e.bytes()).expect("key copied from UTF-8"),
                e.value,
            )
        })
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
                .find(hash_str(key), |e| e.matches(key))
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
                .find_mut(hash_str(key), |e| e.matches(key))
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

#[test]
fn short_text_counter_buckets_fit_in_thirty_two_bytes() {
    assert!(std::mem::size_of::<Entry>() <= 32);
}

#[test]
#[cfg(target_pointer_width = "64")]
fn counter_order_can_exceed_the_compact_range() {
    let position = u32::MAX as usize + 1;
    let mut entry = Entry::new("🍀", i64::MAX, position);
    assert_eq!(entry.order(), position);
    assert!(entry.matches("🍀"));
    entry.reorder(7);
    assert_eq!(entry.order(), 7);
    assert_eq!(entry.value, i64::MAX);
}
