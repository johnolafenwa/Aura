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

/// Strings ending in consecutive decimal numbers, such as `item9`,
/// `item10`, ... . The prefix and first index reconstruct each exact key
/// in insertion order. A gap, deletion or other spelling switches back
/// to a regular hash table.
#[derive(Clone, Debug)]
struct Numbered {
    prefix: Box<str>,
    first: usize,
    values: Vec<i64>,
}

impl Numbered {
    /// Only canonical unsigned decimal spellings identify a slot. In
    /// particular Rust's integer parser also accepts a leading plus.
    #[inline]
    fn number(suffix: &str) -> Option<usize> {
        let bytes = suffix.as_bytes();
        if !bytes.first()?.is_ascii_digit() || (bytes.len() > 1 && bytes[0] == b'0') {
            return None;
        }
        suffix.parse().ok()
    }

    fn from_small(small: &Small<(Text, i64)>) -> Option<Self> {
        let first_key = small.entries.first()?.0.as_str();
        let prefix = first_key.trim_end_matches(|c: char| c.is_ascii_digit());
        let first = Self::number(&first_key[prefix.len()..])?;
        for (index, (key, _)) in small.entries.iter().enumerate().skip(1) {
            if Self::number(key.strip_prefix(prefix)?)? != first.checked_add(index)? {
                return None;
            }
        }
        Some(Self {
            prefix: prefix.into(),
            first,
            values: small.entries.iter().map(|(_, value)| *value).collect(),
        })
    }

    #[inline]
    fn slot(&self, key: &str) -> Option<usize> {
        Self::number(key.strip_prefix(self.prefix.as_ref())?)?.checked_sub(self.first)
    }

    fn put(&mut self, key: &str, value: i64) -> bool {
        let Some(index) = self.slot(key) else {
            return false;
        };
        if index == self.values.len() {
            self.values.push(value);
        } else if let Some(slot) = self.values.get_mut(index) {
            *slot = value;
        } else {
            return false;
        }
        true
    }

    fn pairs(&self) -> impl Iterator<Item = (String, i64)> + '_ {
        self.values.iter().enumerate().map(|(index, &value)| {
            // Each stored index came from a representable number.
            (format!("{}{}", self.prefix, self.first + index), value)
        })
    }

    fn hashed(&self) -> Buckets {
        let next = self.values.len();
        let mut table = HashTable::with_capacity(next + 1);
        for (order, (key, value)) in self.pairs().enumerate() {
            table.insert_unique(hash_str(&key), Entry::new(key, value, order), Entry::hash);
        }
        Buckets::Large { table, next }
    }
}

#[derive(Clone, Debug)]
enum Buckets {
    Small(Small<(Text, i64)>),
    Numbered(Numbered),
    Large {
        table: HashTable<Entry>,
        next: usize,
    },
}

impl Small<(Text, i64)> {
    #[inline(always)]
    fn short_slot(&self, key: ShortBytes) -> Option<usize> {
        let index = self.first_name(key)?;
        if self.entries.get(index)?.0.inline_has_short_bytes(key) == Some(true) {
            return Some(index);
        }
        self.check_candidates(index, key)
    }

    // The first matching hint can be a collision or a heap-backed key.
    // Nothing before it can match. Check the remaining names in order.
    #[inline(never)]
    fn check_candidates(&self, first: usize, key: ShortBytes) -> Option<usize> {
        self.entries[first..]
            .iter()
            .position(|(text, _)| text.has_short_bytes(key))
            .map(|offset| first + offset)
    }

    #[inline]
    fn counter_slot(&self, key: &str) -> Option<usize> {
        if let Some(short) = ShortBytes::of(key.as_bytes()) {
            return self.short_slot(short);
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
            Buckets::Numbered(keys) => keys.values.len(),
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
            if let Some(mut keys) = Numbered::from_small(small) {
                if keys.put(text, value) {
                    self.buckets = Buckets::Numbered(keys);
                    return;
                }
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
        if let Buckets::Numbered(keys) = &mut self.buckets {
            if keys.put(text, value) {
                return;
            }
            self.buckets = keys.hashed();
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
        if let Buckets::Numbered(keys) = &self.buckets {
            keys.values.get(keys.slot(key)?)?;
            self.buckets = keys.hashed();
        }
        let (table, next) = match &mut self.buckets {
            Buckets::Numbered(_) => unreachable!(),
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
                .into_eager();
        }
        Buckets::Numbered(keys) => {
            return keys
                .pairs()
                .map(|(key, value)| pair(key.into(), value))
                .collect::<DictEntries>()
                .into_eager();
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
    /// A leaf read cannot allocate or invoke user code. Another
    /// representation takes the full lookup.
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
            Buckets::Numbered(keys) => keys.slot(key).and_then(|index| keys.values.get(index)),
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
    pub(crate) fn text_word_mut<const SEED: bool>(
        &mut self,
        key: &str,
    ) -> Option<Option<&mut i64>> {
        let Storage::TextWords(words) = &mut self.storage else {
            return None;
        };
        let words = TextWords::unobserved_mut(words)?;
        Some(match &mut words.buckets {
            Buckets::Small(small) => small.counter_slot(key).map(|i| &mut small.entries[i].1),
            Buckets::Numbered(keys) => keys.slot(key).and_then(|index| keys.values.get_mut(index)),
            Buckets::Large { table, next } => {
                if SEED {
                    let slot = table
                        .entry(hash_str(key), |e| e.matches(key), Entry::hash)
                        .or_insert_with(|| {
                            let order = *next;
                            *next += 1;
                            Entry::new(key, 0, order)
                        });
                    Some(&mut slot.into_mut().value)
                } else {
                    table
                        .find_mut(hash_str(key), |e| e.matches(key))
                        .map(|e| &mut e.value)
                }
            }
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
fn inline_counters_find_all_colliding_names_after_removal_and_a_snapshot() {
    // These two-byte names collide even in the full one-byte hint.
    let keys = ["ac", "bn", "cy", "ym", "zx", "", "a\0", "🍀"];
    let first = Text::from(keys[0]).short_bytes().unwrap().hint_byte();
    for key in &keys[1..5] {
        assert_eq!(Text::from(*key).short_bytes().unwrap().hint_byte(), first);
    }
    let mut dict = DictEntries::default();
    for (i, key) in keys.iter().enumerate() {
        dict.set_text_word(*key, i as i64);
    }
    let snapshot = dict.clone();
    for (i, key) in keys.iter().enumerate() {
        assert_eq!(dict.inline_text_word(&Text::from(*key)), Some(i as i64));
        assert_eq!(dict.take_text_word(key), Some(Some(i as i64)));
        assert_eq!(dict.inline_text_word(&Text::from(*key)), None);
        dict.set_text_word(key.to_string(), -1 - i as i64);
        for (j, name) in keys.iter().enumerate() {
            assert_eq!(
                dict.inline_text_word(&Text::from(*name)),
                Some(if j <= i { -1 - j as i64 } else { j as i64 })
            );
            assert_eq!(
                snapshot.inline_text_word(&Text::from(*name)),
                Some(j as i64)
            );
        }
        for miss in ["a", "a\0\0", "abcdefgh", "abcdefghx"] {
            assert_eq!(dict.inline_text_word(&Text::from(miss)), None);
        }
    }
    dict.set_text_word("a ninth entry", 9);
    assert_eq!(dict.inline_text_word(&Text::from("ac")), None);
    assert_eq!(dict.get_text_word("ac"), Some(Some(-1)));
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

#[test]
fn consecutive_numbered_keys_skip_the_hash_table_until_a_gap_or_deletion() {
    fn hashed(words: &DictEntries) -> bool {
        let Storage::TextWords(entries) = &words.storage else {
            panic!("expected unobserved text counters");
        };
        matches!(entries.buckets, Buckets::Large { .. })
    }

    for (prefix, first) in [
        ("", 0),
        ("key-", 8),
        ("α\0#", 997),
        ("long prefix for a row ", usize::MAX - 50),
    ] {
        let mut words = DictEntries::default();
        for i in 0..=50 {
            words.set_text_word(format!("{prefix}{}", first + i), i as i64);
        }
        assert_eq!(words.len(), 51);
        assert!(!hashed(&words));
        let mut copy = words.clone();
        let key = format!("{prefix}{}", first + 13);
        *copy.text_word_mut::<false>(&key).unwrap().unwrap() = -42;
        assert_eq!(words.get_text_word(&key), Some(Some(13)));
        assert_eq!(copy.get_text_word(&key), Some(Some(-42)));
        for part in [
            "",
            "+9",
            "-1",
            "09",
            "0xA",
            "９",
            " 9",
            "18446744073709551616",
        ] {
            let other = format!("{prefix}{part}");
            assert_eq!(copy.get_text_word(&other), Some(None));
            assert_eq!(copy.take_text_word(&other), Some(None));
        }
        assert!(!hashed(&copy));
        copy.set_text_word(format!("{prefix}0{}", first + 13), 21);
        assert!(hashed(&copy));
        assert_eq!(copy.get_text_word(&key), Some(Some(-42)));
        assert_eq!(
            copy.get_text_word(&format!("{prefix}0{}", first + 13)),
            Some(Some(21))
        );
        assert_eq!(words.take_text_word(&key), Some(Some(13)));
        assert!(hashed(&words));
        words.set_text_word(&key, 42);
        assert_eq!(
            words.iter().last(),
            Some(&(
                Value::String(key.into()),
                Value::Int(IntegerValue::from_i64(42))
            ))
        );
    }
}
