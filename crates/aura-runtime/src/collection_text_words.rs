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
        hash_numbers(self.pairs(), self.values.len())
    }
}

/// A sufficiently dense set of numeric suffixes can index a table of
/// positions even when inserts are out of order. Position zero means
/// absent. Positive positions are one-based indices in insertion order.
/// Both suffix and position must fit in 16 bits.
#[derive(Clone, Debug)]
struct IndexedNumbers {
    prefix: Box<str>,
    positions: Vec<u16>,
    entries: Vec<Option<(u16, i64)>>,
    len: usize,
}

impl IndexedNumbers {
    const SAMPLE: usize = 1024;

    /// A slot uses at most five decimal digits. Check each byte and
    /// accumulate in u32 so only the final conversion can overflow.
    #[inline]
    fn decimal(bytes: &[u8]) -> Option<u16> {
        #[inline]
        fn digit(b: u8) -> Option<u32> {
            let d = b.wrapping_sub(b'0');
            (d < 10).then_some(u32::from(d))
        }
        if bytes.len() > 1 && bytes[0] == b'0' {
            return None;
        }
        let n = match *bytes {
            [a] => digit(a)?,
            [a, b] => digit(a)? * 10 + digit(b)?,
            [a, b, c] => digit(a)? * 100 + digit(b)? * 10 + digit(c)?,
            [a, b, c, d] => digit(a)? * 1000 + digit(b)? * 100 + digit(c)? * 10 + digit(d)?,
            [a, b, c, d, e] => {
                digit(a)? * 10000 + digit(b)? * 1000 + digit(c)? * 100 + digit(d)? * 10 + digit(e)?
            }
            _ => return None,
        };
        u16::try_from(n).ok()
    }

    #[inline]
    fn suffix(prefix: &str, key: &str) -> Option<u16> {
        let (head, digits) = key.as_bytes().split_at_checked(prefix.len())?;
        if !short_bytes_eq(head, prefix.as_bytes()) {
            return None;
        }
        Self::decimal(digits)
    }

    /// Called with a full sequence of insertion positions and no holes.
    /// Limit the starting index to 32 positions per live counter.
    fn from_table(table: &HashTable<Entry>) -> Option<Self> {
        let text = std::str::from_utf8(table.iter().next()?.bytes()).ok()?;
        let prefix = text.trim_end_matches(|ch: char| ch.is_ascii_digit());
        Self::suffix(prefix, text)?;
        let mut max = 0;
        let mut entries = vec![None; table.len()];
        for entry in table.iter() {
            let key = std::str::from_utf8(entry.bytes()).ok()?;
            let number = Self::suffix(prefix, key)?;
            max = max.max(usize::from(number));
            if max >= 32 * table.len() {
                return None;
            }
            entries[entry.order()] = Some((number, entry.value));
        }
        let mut positions = vec![0; max + 1];
        for (i, &(number, _)) in entries.iter().flatten().enumerate() {
            positions[usize::from(number)] = u16::try_from(i + 1).ok()?;
        }
        Some(Self {
            prefix: prefix.into(),
            positions,
            entries,
            len: table.len(),
        })
    }

    #[inline]
    fn slot(&self, key: &str) -> Option<usize> {
        let n = Self::suffix(&self.prefix, key)?;
        usize::from(*self.positions.get(usize::from(n))?).checked_sub(1)
    }

    fn put(&mut self, key: &str, value: i64) -> bool {
        let Some(n) = Self::suffix(&self.prefix, key) else {
            return false;
        };
        let index = usize::from(n);
        if index >= self.positions.len() {
            self.positions.resize(index + 1, 0);
        }
        let pos = &mut self.positions[index];
        if *pos != 0 {
            self.entries[usize::from(*pos) - 1] = Some((n, value));
            return true;
        }
        let Ok(next) = u16::try_from(self.entries.len() + 1) else {
            return false;
        };
        *pos = next;
        self.entries.push(Some((n, value)));
        self.len += 1;
        true
    }

    fn remove(&mut self, key: &str) -> Option<i64> {
        let i = self.slot(key)?;
        let (n, value) = self.entries[i].take()?;
        self.positions[usize::from(n)] = 0;
        self.len -= 1;
        if self.entries.len() > 2 * self.len + 64 {
            self.entries.retain(Option::is_some);
            for (i, &(n, _)) in self.entries.iter().flatten().enumerate() {
                // Compaction only decreases positions.
                self.positions[usize::from(n)] = (i + 1) as u16;
            }
        }
        Some(value)
    }

    fn pairs(&self) -> impl Iterator<Item = (String, i64)> + '_ {
        self.entries
            .iter()
            .flatten()
            .map(|&(n, v)| (format!("{}{n}", self.prefix), v))
    }
}

fn hash_numbers(pairs: impl Iterator<Item = (String, i64)>, next: usize) -> Buckets {
    let mut table = HashTable::with_capacity(next + 1);
    for (order, (key, value)) in pairs.enumerate() {
        table.insert_unique(hash_str(&key), Entry::new(key, value, order), Entry::hash);
    }
    Buckets::Large {
        table: CounterTable::One(table),
        next,
    }
}

/// Each key holds up to seven UTF-8 bytes and one length byte. Equal
/// words mean equal names, including embedded or trailing zero bytes.
/// Give a key its preferred slot when free. A collision or deletion
/// can leave a key anywhere else, so a miss checks the whole array.
/// Keep insertion order separately so the first read of a key and
/// its counter can use the hash directly.
#[derive(Clone, Debug, Default)]
struct Packed {
    keys: [u64; INDEX_THRESHOLD],
    values: [i64; INDEX_THRESHOLD],
    order: [u8; INDEX_THRESHOLD],
    len: usize,
}

impl Packed {
    #[inline(always)]
    fn preferred(key: u64) -> usize {
        (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (u64::BITS - INDEX_THRESHOLD.ilog2())) as usize
    }

    #[inline(always)]
    fn slot(&self, key: u64) -> Option<usize> {
        let i = Self::preferred(key);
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
        let mut i = Self::preferred(key);
        if self.keys[i] != 0 {
            i = self.scan(0).expect("a non-full table has an empty slot");
        }
        self.keys[i] = key;
        self.values[i] = value;
        self.order[self.len] = i as u8;
        self.len += 1;
        true
    }

    fn remove(&mut self, key: &str) -> Option<i64> {
        let i = self.find(key)?;
        let value = self.values[i];
        self.keys[i] = 0;
        let rank = self.order[..self.len]
            .iter()
            .position(|&slot| usize::from(slot) == i)
            .expect("a live key has an insertion position");
        self.order.copy_within(rank + 1..self.len, rank);
        self.len -= 1;
        Some(value)
    }

    fn pairs(&self) -> impl Iterator<Item = (Text, i64)> + '_ {
        self.order[..self.len].iter().map(|&slot| {
            let i = usize::from(slot);
            let bytes = self.keys[i].to_le_bytes();
            let value = self.values[i];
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

/// A large counter grows one part at a time. Each growth rehashes
/// only that part and needs room for one replacement table.
/// The global position on each entry still determines insertion order.
#[derive(Clone, Debug)]
enum CounterTable {
    One(HashTable<Entry>),
    Split(Box<Parts>),
}

const COUNTER_PARTS: usize = 32;

#[derive(Clone, Debug)]
struct Parts {
    tables: [HashTable<Entry>; COUNTER_PARTS],
    len: usize,
}

impl Parts {
    // Use neither the low bits that select the bucket nor the high
    // bits that hashbrown uses to filter candidates.
    fn index(hash: u64) -> usize {
        (hash >> 32) as usize % COUNTER_PARTS
    }
}

impl CounterTable {
    fn len(&self) -> usize {
        match self {
            Self::One(table) => table.len(),
            Self::Split(parts) => parts.len,
        }
    }

    fn parts(&self) -> &[HashTable<Entry>] {
        match self {
            Self::One(table) => std::slice::from_ref(table),
            Self::Split(parts) => &parts.tables,
        }
    }

    fn parts_mut(&mut self) -> &mut [HashTable<Entry>] {
        match self {
            Self::One(table) => std::slice::from_mut(table),
            Self::Split(parts) => &mut parts.tables,
        }
    }

    #[cold]
    fn split(&mut self) {
        let Self::One(table) = self else { return };
        let len = table.len();
        let mut parts = Box::new(Parts {
            tables: std::array::from_fn(|_| HashTable::with_capacity(len / COUNTER_PARTS + 1)),
            len,
        });
        for entry in table.drain() {
            let hash = entry.hash();
            parts.tables[Parts::index(hash)].insert_unique(hash, entry, Entry::hash);
        }
        *self = Self::Split(parts);
    }

    #[inline]
    fn read(&self, hash: u64) -> &HashTable<Entry> {
        match self {
            Self::One(table) => table,
            Self::Split(parts) => &parts.tables[Parts::index(hash)],
        }
    }

    /// Only the split form needs a separate total. Update it on each
    /// insertion and successful removal.
    #[inline]
    fn write(&mut self, hash: u64, grow: bool) -> (&mut HashTable<Entry>, Option<&mut usize>) {
        if grow
            && matches!(self, Self::One(table)
            if table.len() >= IndexedNumbers::SAMPLE && table.len() == table.capacity())
        {
            self.split();
        }
        match self {
            Self::One(table) => (table, None),
            Self::Split(parts) => (&mut parts.tables[Parts::index(hash)], Some(&mut parts.len)),
        }
    }
}

#[derive(Clone, Debug)]
enum Buckets {
    Packed(Box<Packed>),
    Small(Small<(Text, i64)>),
    Numbered(Numbered),
    Indexed(Box<IndexedNumbers>),
    Large { table: CounterTable, next: usize },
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
            Buckets::Indexed(keys) => keys.len,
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
            self.buckets = Buckets::Large {
                table: CounterTable::One(table),
                next,
            };
        }
        if let Buckets::Numbered(keys) = &mut self.buckets {
            if keys.put(text, value) {
                return;
            }
            self.buckets = keys.hashed();
        }
        if let Buckets::Indexed(keys) = &mut self.buckets {
            if keys.put(text, value) {
                return;
            }
            self.buckets = hash_numbers(keys.pairs(), keys.len);
        }
        let Buckets::Large { table, next } = &mut self.buckets else {
            unreachable!()
        };
        let hash = hash_str(text);
        let (part, count) = table.write(hash, true);
        let entry = part.entry(hash, |e| e.matches(text), Entry::hash);
        match entry {
            hashbrown::hash_table::Entry::Occupied(mut slot) => slot.get_mut().value = value,
            hashbrown::hash_table::Entry::Vacant(slot) => {
                slot.insert(Entry::new(key, value, *next));
                *next += 1;
                if let Some(count) = count {
                    *count += 1;
                } else if *next == IndexedNumbers::SAMPLE && part.len() == *next {
                    if let Some(keys) = IndexedNumbers::from_table(part) {
                        self.buckets = Buckets::Indexed(Box::new(keys));
                    }
                }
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
            Buckets::Indexed(keys) => return keys.remove(key),
            Buckets::Small(small) => {
                let slot = small.counter_slot(key)?;
                small.names.copy_within(slot + 1.., slot);
                return Some(small.entries.remove(slot).1);
            }
            Buckets::Large { table, next } => (table, next),
        };
        let hash = hash_str(key);
        let (part, count) = table.write(hash, false);
        let slot = part.find_entry(hash, |e| e.matches(key)).ok()?;
        let (entry, _) = slot.remove();
        if let Some(count) = count {
            *count -= 1;
        }
        // Bound the space needed to recover insertion order after churn.
        if *next > 2 * table.len() + 64 {
            let mut order = Vec::with_capacity(*next);
            order.resize_with(*next, || None);
            for e in table.parts_mut().iter_mut().flat_map(HashTable::iter_mut) {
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
        Buckets::Indexed(keys) => {
            return keys
                .pairs()
                .map(|(key, value)| pair(key.into(), value))
                .collect::<DictEntries>()
                .into_eager();
        }
        Buckets::Large { table, next } => (table, *next),
    };
    let mut order = vec![None; next];
    for e in table.parts().iter().flat_map(HashTable::iter) {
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

    /// A numbered counter can answer directly from a borrowed view.
    /// Check the representation before validating the view so every
    /// other dictionary can go straight to its usual lookup.
    #[inline(always)]
    pub(crate) fn numbered_text_word(&self, bytes: &[u8]) -> Option<Option<i64>> {
        let Storage::TextWords(words) = &self.storage else {
            return None;
        };
        let Buckets::Indexed(keys) = &words.buckets else {
            return None;
        };
        let key = if bytes.is_ascii() {
            // SAFETY: every ASCII string is UTF-8.
            unsafe { std::str::from_utf8_unchecked(bytes) }
        } else {
            std::str::from_utf8(bytes).ok()?
        };
        Some(
            keys.slot(key)
                .and_then(|i| keys.entries.get(i)?.as_ref().map(|e| e.1)),
        )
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
            Buckets::Indexed(keys) => keys
                .slot(key)
                .and_then(|i| keys.entries[i].as_ref().map(|e| &e.1)),
            Buckets::Numbered(keys) => keys.slot(key).and_then(|index| keys.values.get(index)),
            Buckets::Large { table, .. } => {
                let hash = hash_str(key);
                table
                    .read(hash)
                    .find(hash, |e| e.matches(key))
                    .map(|e| &e.value)
            }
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
            Buckets::Indexed(keys) => keys
                .slot(key)
                .and_then(|i| keys.entries[i].as_mut().map(|e| &mut e.1)),
            Buckets::Numbered(keys) => keys.slot(key).and_then(|index| keys.values.get_mut(index)),
            Buckets::Large { table, next } => {
                let hash = hash_str(key);
                let (part, count) = table.write(hash, SEED);
                if SEED {
                    let slot = part
                        .entry(hash, |e| e.matches(key), Entry::hash)
                        .or_insert_with(|| {
                            let order = *next;
                            *next += 1;
                            if let Some(count) = count {
                                *count += 1;
                            }
                            Entry::new(key, 0, order)
                        });
                    Some(&mut slot.into_mut().value)
                } else {
                    part.find_mut(hash, |e| e.matches(key))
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
fn short_counter_words_fit_eight_pairs_and_one_order_byte_each() {
    assert!(std::mem::size_of::<Packed>() <= 144);
    let mut table = Packed::default();
    // Choose eight names with the same top three hash bits.
    let names = (0..1000)
        .map(|n| format!("key{n}"))
        .filter_map(|name| {
            let key = ShortBytes::of(name.as_bytes())?.packed()?;
            (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 61 == 2).then_some((name, key))
        })
        .take(INDEX_THRESHOLD)
        .collect::<Vec<_>>();
    assert_eq!(names.len(), INDEX_THRESHOLD);
    for (i, &(_, key)) in names.iter().enumerate() {
        assert!(table.put(key, i as i64));
    }
    for (i, (name, key)) in names.iter().enumerate() {
        assert_eq!(table.remove(name), Some(i as i64));
        assert_eq!(table.find(name), None);
        assert!(table.put(*key, -(i as i64)));
    }
    for (i, (name, value)) in table.pairs().enumerate() {
        assert_eq!(name.as_str(), names[i].0);
        assert_eq!(value, -(i as i64));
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

#[test]
fn indexed_numbered_counters_match_sparse_order_and_do_not_alias_spellings() {
    fn indexed(dict: &DictEntries) -> bool {
        matches!(&dict.storage, Storage::TextWords(entries) if matches!(entries.buckets, Buckets::Indexed(_)))
    }
    fn entries(dict: &DictEntries) -> Vec<(Value, Value)> {
        dict.iter().cloned().collect()
    }
    fn pair(key: String, value: i64) -> (Value, Value) {
        (
            Value::String(key.into()),
            Value::Int(IntegerValue::from_i64(value)),
        )
    }
    for prefix in ["", "agent:", "🎸\0"] {
        let mut dict = DictEntries::default();
        let mut expected = Vec::new();
        for i in 0..1024 {
            let key = format!("{prefix}{}", i * 17);
            dict.set_text_word(&key, i as i64);
            expected.push(pair(key, i as i64));
        }
        assert!(indexed(&dict));
        assert_eq!(dict.len(), 1024);
        let unchanged = dict.clone();
        let zero = format!("{prefix}0");
        dict.set_text_word(&zero, i64::MIN);
        assert_eq!(dict.get_text_word(&zero), Some(Some(i64::MIN)));
        assert_eq!(unchanged.get_text_word(&zero), Some(Some(0)));
        for bad in [
            "",
            "+0",
            "-0",
            "00",
            "017",
            " 17",
            "１",
            "1\0",
            "1p",
            "18446744073709551616",
        ] {
            let other = format!("{prefix}{bad}");
            assert_eq!(dict.get_text_word(&other), Some(None));
            assert_eq!(dict.take_text_word(&other), Some(None));
        }
        assert!(indexed(&dict));
        assert_eq!(dict.take_text_word(&zero), Some(Some(i64::MIN)));
        assert_eq!(dict.take_text_word(&zero), Some(None));
        assert_eq!(dict.get_text_word(&zero), Some(None));
        dict.set_text_word(&zero, 42);
        *dict.text_word_mut::<false>(&zero).unwrap().unwrap() = i64::MAX;
        assert_eq!(entries(&unchanged), expected);
        expected.remove(0);
        expected.push(pair(zero.clone(), i64::MAX));
        for suffix in ["later", "017", "-1", "65536", "18446744073709551615"] {
            let mut expanded = dict.clone();
            let new = format!("{prefix}{suffix}");
            expanded.set_text_word(&new, -12);
            assert!(!indexed(&expanded));
            assert_eq!(expanded.get_text_word(&zero), Some(Some(i64::MAX)));
            assert_eq!(expanded.get_text_word(&new), Some(Some(-12)));
            let mut after = expected.clone();
            after.push(pair(new, -12));
            assert_eq!(entries(&expanded), after);
        }
        assert!(indexed(&dict));
        assert_eq!(entries(&dict), expected);
    }
}

#[test]
fn indexed_numbered_counters_compact_deleted_slots_and_keep_snapshot_order() {
    let mut dict = DictEntries::default();
    let mut order = std::collections::VecDeque::new();
    let mut values = std::collections::HashMap::new();
    for i in 0..19000 {
        let target = i * 137 % 24001;
        let name = format!("row/{target}");
        let value = i64::from(i) - 4096;
        // Empty dictionaries start in the generic representation.
        assert_eq!(
            dict.get_text_word(&name),
            (i > 0).then(|| values.get(&name).copied())
        );
        dict.set_text_word(&name, value);
        order.push_back(name.clone());
        values.insert(name.clone(), value);
        if order.len() > 1365 {
            let first = order.pop_front().unwrap();
            assert_eq!(dict.take_text_word(&first), Some(values.remove(&first)));
            assert_eq!(dict.get_text_word(&first), Some(None));
        }
        if i == 1023 || i % 1071 == 0 && i > 1023 {
            assert!(
                matches!(&dict.storage, Storage::TextWords(entries) if matches!(entries.buckets, Buckets::Indexed(_)))
            );
            let mut copy = dict.clone();
            copy.set_text_word(&name, i64::MAX);
            assert_eq!(dict.get_text_word(&name), Some(Some(value)));
            assert_eq!(copy.get_text_word(&name), Some(Some(i64::MAX)));
            assert_eq!(copy.len(), order.len());
            assert!(copy
                .iter()
                .zip(&order)
                .all(|((k, _), key)| k == &Value::String(key.as_str().into())));
        }
    }
    assert_eq!(dict.len(), order.len());
    for ((key, value), name) in dict.iter().zip(order) {
        assert_eq!(key, &Value::String(name.as_str().into()));
        assert_eq!(value, &Value::Int(IntegerValue::from_i64(values[&name])));
    }
}

#[test]
fn indexed_numbered_counters_keep_maximum_suffix_and_expand_before_position_wraps() {
    let mut dict = DictEntries::default();
    for i in (0..1024).rev().chain(1024..65534).chain([65535]) {
        dict.set_text_word(&format!("n/{i}"), i as i64);
    }
    assert!(matches!(&dict.storage, Storage::TextWords(entries)
        if matches!(entries.buckets, Buckets::Indexed(_))));
    assert_eq!(dict.len(), 65535);
    assert_eq!(dict.get_text_word("n/65535"), Some(Some(65535)));
    dict.set_text_word("n/65535", i64::MIN);
    assert_eq!(dict.get_text_word("n/65535"), Some(Some(i64::MIN)));
    assert_eq!(dict.get_text_word("n/65534"), Some(None));
    dict.set_text_word("n/65534", i64::MAX);
    assert!(matches!(&dict.storage, Storage::TextWords(entries)
        if matches!(entries.buckets, Buckets::Large { .. })));
    assert_eq!(dict.len(), 65536);
    assert_eq!(dict.get_text_word("n/65535"), Some(Some(i64::MIN)));
    assert_eq!(dict.get_text_word("n/65534"), Some(Some(i64::MAX)));
    for ((key, _), n) in dict
        .iter()
        .zip((0..1024).rev().chain(1024..65534).chain([65535, 65534]))
    {
        assert_eq!(key, &Value::String(format!("n/{n}").into()));
    }
}

#[test]
fn indexed_numbered_counters_refuse_mixed_or_sparse_samples() {
    for bad in [
        "別/19", "k/0019", "k/-19", "k/+19", "k/32768", "k/65536", "k/７", "k/",
    ] {
        let mut dict = DictEntries::default();
        for i in (0..1024).rev() {
            let key = if i == 19 {
                bad.to_string()
            } else {
                format!("k/{i}")
            };
            dict.set_text_word(&key, i as i64);
        }
        assert!(
            matches!(&dict.storage, Storage::TextWords(entries)
            if matches!(entries.buckets, Buckets::Large { .. })),
            "{bad}"
        );
        assert_eq!(dict.get_text_word("k/19"), Some(None));
        assert_eq!(dict.get_text_word(bad), Some(Some(19)));
    }
}

#[test]
fn compact_decimal_keys_accept_exactly_one_spelling_of_each_suffix() {
    for n in 0..=u16::MAX {
        let text = n.to_string();
        assert_eq!(IndexedNumbers::decimal(text.as_bytes()), Some(n));
        assert_eq!(IndexedNumbers::decimal(format!("0{n}").as_bytes()), None);
    }
    for bad in [
        "", "+1", "-2", "65536", "99999", "100000", "１", "١", "42 ", "2\0",
    ] {
        assert_eq!(IndexedNumbers::decimal(bad.as_bytes()), None, "{bad:?}");
    }
    // Every byte position must reject a nondigit, including punctuation
    // whose low four bits match those of an ASCII digit.
    for n in 1..=5 {
        for i in 0..n {
            for b in 0..=255_u8 {
                if !b.is_ascii_digit() {
                    let mut digits = [b'1'; 5];
                    digits[i] = b;
                    assert_eq!(IndexedNumbers::decimal(&digits[..n]), None, "{digits:?}");
                }
            }
        }
    }
    for prefix in [
        "",
        "a",
        "ab",
        "α0",
        "word",
        "中🦀",
        "number: ",
        "a longer prefix than sixteen bytes/",
    ] {
        assert_eq!(
            IndexedNumbers::suffix(prefix, &format!("{prefix}919")),
            Some(919)
        );
        assert_eq!(
            IndexedNumbers::suffix(prefix, &format!("?{prefix}919")),
            None
        );
        assert_eq!(IndexedNumbers::suffix(prefix, prefix), None);
    }
}

#[test]
fn large_counters_split_growth_without_changing_order_or_borrowed_values() {
    fn key(n: i64) -> String {
        match n % 3 {
            0 => format!("x{n}!"),
            1 => format!("{n}\0🐈"),
            _ => format!("a long string with a private suffix {n}"),
        }
    }
    for seed in [false, true] {
        let mut entries = DictEntries::default();
        for n in 0..12_000 {
            let k = key(n);
            if seed && n >= 10 {
                let value = entries.text_word_mut::<true>(&k).unwrap().unwrap();
                assert_eq!(*value, 0);
                *value = n;
            } else {
                entries.set_text_word(&k, n);
            }
        }
        let Storage::TextWords(words) = &entries.storage else {
            panic!()
        };
        let Buckets::Large { table, .. } = &words.buckets else {
            panic!()
        };
        assert!(table.parts().len() > 1);
        assert_eq!(entries.len(), 12_000);
        let snapshot = entries.clone();
        for n in 0..10_000 {
            let k = key(n);
            assert_eq!(entries.take_text_word(&k), Some(Some(n)));
            assert_eq!(entries.take_text_word(&k), Some(None));
            assert_eq!(entries.text_word_mut::<false>(&k), Some(None));
        }
        for n in (0..12_000).rev() {
            let k = key(n);
            assert_eq!(snapshot.get_text_word(&k), Some(Some(n)));
            if n % 2 == 0 {
                entries.set_text_word(&k, -n);
            } else if n >= 10_000 {
                *entries.text_word_mut::<true>(&k).unwrap().unwrap() += 1;
            }
        }
        assert_eq!(entries.len(), 7_000);
        let ordered = (10_000..12_000).chain((0..10_000).rev().filter(|n| n % 2 == 0));
        for (index, n) in ordered.enumerate() {
            let k = key(n);
            let value = if n % 2 == 0 { -n } else { n + 1 };
            assert_eq!(entries.get_text_word(&k), Some(Some(value)));
            assert_eq!(entries.position_str(&k), Some(index));
        }
        assert_eq!(snapshot.len(), 12_000);
        for (n, (k, _)) in snapshot.iter().enumerate() {
            assert_eq!(k, &Value::String(key(n as i64).into()));
        }
    }
}
