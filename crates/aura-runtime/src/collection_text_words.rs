//! A dictionary populated through string keys and int64 stores can keep
//! the key and the word together. Small dictionaries pack short names
//! or use ordinary name hints. Larger dictionaries use one hash bucket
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

/// Each key holds up to seven UTF-8 bytes and one length byte. Equal
/// words mean equal names, including embedded or trailing zero bytes.
/// Keep the keys and values in insertion order. The index is only a
/// hint, so a collision cannot hide a key.
#[derive(Clone, Debug, Default)]
struct Packed {
    keys: [u64; INDEX_THRESHOLD],
    values: [i64; INDEX_THRESHOLD],
    hints: [u8; 32],
    len: usize,
}

impl Packed {
    #[inline(always)]
    fn hint(key: u64) -> usize {
        (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 59) as usize
    }

    #[inline(always)]
    fn slot(&self, key: u64) -> Option<usize> {
        let i = self.hints[Self::hint(key)] as usize;
        if self.keys[i] == key {
            return Some(i);
        }
        self.scan(key)
    }

    #[inline(never)]
    fn scan(&self, key: u64) -> Option<usize> {
        self.keys.iter().position(|&word| word == key)
    }

    #[inline]
    fn find(&self, key: &str) -> Option<usize> {
        self.slot(ShortBytes::of(key.as_bytes())?.packed()?)
    }

    fn put(&mut self, key: u64, value: i64) -> bool {
        if let Some(i) = self.slot(key) {
            self.values[i] = value;
            return true;
        }
        if self.len == INDEX_THRESHOLD {
            return false;
        }
        self.keys[self.len] = key;
        self.values[self.len] = value;
        self.hints[Self::hint(key)] = self.len as u8;
        self.len += 1;
        true
    }

    fn remove(&mut self, key: &str) -> Option<i64> {
        let i = self.find(key)?;
        let value = self.values[i];
        self.keys.copy_within(i + 1..self.len, i);
        self.values.copy_within(i + 1..self.len, i);
        self.len -= 1;
        self.keys[self.len] = 0;
        for (i, &key) in self.keys[..self.len].iter().enumerate() {
            self.hints[Self::hint(key)] = i as u8;
        }
        Some(value)
    }

    fn pairs(&self) -> impl Iterator<Item = (Text, i64)> + '_ {
        self.keys[..self.len]
            .iter()
            .zip(&self.values)
            .map(|(key, &value)| {
                let bytes = key.to_le_bytes();
                let key = Text::from_utf8(&bytes[..usize::from(bytes[7] - 1)])
                    .expect("key copied from UTF-8");
                (key, value)
            })
    }

    fn expand(&self) -> Small<(Text, i64)> {
        let mut small = Small::default();
        small.entries.reserve(INDEX_THRESHOLD);
        for (i, (key, value)) in self.pairs().enumerate() {
            small.names[i] = key.short_bytes().unwrap().hint_byte();
            small.entries.push((key, value));
        }
        small
    }
}

#[derive(Clone, Debug)]
enum Buckets {
    Packed(Box<Packed>),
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
            Buckets::Packed(keys) => keys.len,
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
        if let Buckets::Packed(keys) = &mut self.buckets {
            if ShortBytes::of(text.as_bytes())
                .and_then(ShortBytes::packed)
                .is_some_and(|word| keys.put(word, value))
            {
                return;
            }
            self.buckets = Buckets::Small(keys.expand());
        }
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
            Buckets::Packed(keys) => return keys.remove(key),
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
        Buckets::Packed(keys) => {
            return keys
                .pairs()
                .map(|(k, v)| pair(k, v))
                .collect::<DictEntries>()
                .into_eager();
        }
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
        match &words.buckets {
            Buckets::Packed(keys) => {
                let slot = keys.slot(key.inline_short_bytes()?.packed()?)?;
                Some(keys.values[slot])
            }
            Buckets::Small(small) => {
                let slot = small.short_slot(key.inline_short_bytes()?)?;
                Some(small.entries.get(slot)?.1)
            }
            _ => None,
        }
    }

    /// The outer option distinguishes a generic dictionary from a miss.
    #[inline]
    pub(crate) fn text_word(&self, key: &str) -> Option<Option<&i64>> {
        let Storage::TextWords(words) = &self.storage else {
            return None;
        };
        Some(match &words.buckets {
            Buckets::Packed(keys) => keys.find(key).map(|i| &keys.values[i]),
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
            Buckets::Packed(keys) => keys.find(key).map(|i| &mut keys.values[i]),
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
                buckets: if key.as_ref().len() < 8 {
                    Buckets::Packed(Box::default())
                } else {
                    Buckets::Small(Small::default())
                },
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
    // Exercise both packed names and the expanded small table.
    for last in ["🍀", "🍀🍀"] {
        let keys = ["ac", "bn", "cy", "ym", "zx", "", "a\0", last];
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

#[test]
fn short_counter_words_preserve_exact_keys_order_and_snapshots() {
    fn buckets(dict: &DictEntries) -> &Buckets {
        let Storage::TextWords(entries) = &dict.storage else {
            panic!("expected text counters");
        };
        &entries.buckets
    }
    fn pair(key: &str, value: i64) -> (Value, Value) {
        (
            Value::String(key.into()),
            Value::Int(IntegerValue::from_i64(value)),
        )
    }

    let names = ["", "\0", "a", "a\0", "a\0\0", "1234567", "λ", "🍀✓"];
    let mut dict = DictEntries::default();
    for (i, name) in names.iter().enumerate() {
        dict.set_text_word(*name, i as i64);
    }
    dict.set_text_word("a\0", i64::MIN);
    assert!(matches!(buckets(&dict), Buckets::Packed(_)));
    assert_eq!(dict.len(), INDEX_THRESHOLD);
    let original = dict.clone();
    assert_eq!(dict.take_text_word("a\0"), Some(Some(i64::MIN)));
    assert_eq!(dict.get_text_word("a\0"), Some(None));
    assert_eq!(dict.take_text_word("12345678"), Some(None));
    dict.set_text_word("a\0", i64::MAX);
    *dict.text_word_mut::<false>("🍀✓").unwrap().unwrap() = -1;
    assert_eq!(original.get_text_word("a\0"), Some(Some(i64::MIN)));
    assert_eq!(original.get_text_word("🍀✓"), Some(Some(7)));
    assert!(matches!(buckets(&dict), Buckets::Packed(_)));

    let mut extended = dict.clone();
    assert_eq!(extended.take_text_word("a"), Some(Some(2)));
    extended.set_text_word("1234567\0", 77);
    assert!(matches!(buckets(&extended), Buckets::Small(_)));
    assert_eq!(extended.get_text_word("1234567"), Some(Some(5)));
    assert_eq!(extended.get_text_word("1234567\0"), Some(Some(77)));
    assert_eq!(extended.get_text_word("a"), Some(None));
    assert_eq!(extended.get_text_word("🍀✓"), Some(Some(-1)));
    let mut nine = dict.clone();
    nine.set_text_word("9", 9);
    assert!(matches!(buckets(&nine), Buckets::Large { .. }));
    let mut expected = vec![
        pair("", 0),
        pair("\0", 1),
        pair("a", 2),
        pair("a\0\0", 4),
        pair("1234567", 5),
        pair("λ", 6),
        pair("🍀✓", -1),
        pair("a\0", i64::MAX),
    ];
    assert_eq!(dict.iter().cloned().collect::<Vec<_>>(), expected);
    expected.push(pair("9", 9));
    assert_eq!(nine.iter().cloned().collect::<Vec<_>>(), expected);
    dict.set_text_word("a", 15);
    assert_eq!(dict.iter().nth(2), Some(&pair("a", 15)));
    assert_eq!(original.iter().nth(2), Some(&pair("a", 2)));
}

#[test]
fn short_counter_words_match_an_ordered_map_during_churn() {
    let names = ["", "ac", "bn", "x", "a\0", "a", "🎸", "🦀"];
    let mut dict = DictEntries::default();
    let mut ordered: Vec<(&str, i64)> = Vec::new();
    let mut state = 31u64;
    for step in 0..2048 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let name = names[(state >> 61) as usize];
        let index = ordered.iter().position(|&(key, _)| key == name);
        if step != 0 && state & 32 == 0 {
            assert_eq!(
                dict.take_text_word(name),
                Some(index.map(|i| ordered.remove(i).1))
            );
        } else {
            let value = state as i64;
            dict.set_text_word(name, value);
            if let Some(i) = index {
                ordered[i].1 = value;
            } else {
                ordered.push((name, value));
            }
        }
        assert_eq!(dict.len(), ordered.len());
        for key in names {
            let want = ordered.iter().find(|&&(k, _)| k == key).map(|&(_, v)| v);
            assert_eq!(dict.inline_text_word(&Text::from(key)), want);
            assert_eq!(dict.get_text_word(key), Some(want));
        }
        if step % 71 == 0 {
            let mut copy = dict.clone();
            copy.set_text_word("onlyNew", -99);
            assert!(copy
                .iter()
                .take(ordered.len())
                .zip(&ordered)
                .all(|((k, v), &(key, val))| k == &Value::String(key.into())
                    && v == &Value::Int(IntegerValue::from_i64(val))));
        }
    }
}
