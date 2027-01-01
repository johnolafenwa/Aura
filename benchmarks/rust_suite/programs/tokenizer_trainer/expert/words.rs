//! A hash table from words to values. Nearly all words are short, so their
//! bytes are kept in the table itself and are compared as two numbers.

use hashbrown::HashMap;

/// The bytes of a word of 1 to 15 bytes, with its length in the last byte.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key(u64, u64);

const EMPTY: Key = Key(0, 0);
const LONGEST: usize = 15;

impl Key {
    /// The key of the first `length` bytes of `text`.
    #[inline(always)]
    fn new(text: &[u8], length: usize) -> Self {
        let bytes: [u8; 16] = match text.first_chunk() {
            Some(bytes) => *bytes,
            None => {
                let mut bytes = [0; 16];
                bytes[..text.len()].copy_from_slice(text);
                bytes
            }
        };
        let mask = (1u128 << (8 * length)) - 1;
        let value = (u128::from_le_bytes(bytes) & mask) | ((length as u128) << 120);
        Key(value as u64, (value >> 64) as u64)
    }

    #[inline(always)]
    fn hash(self) -> usize {
        let product =
            u128::from(self.0 ^ 0x9e37_79b9_7f4a_7c15) * u128::from(self.1 ^ 0xbf58_476d_1ce4_e5b9);
        ((product >> 64) as u64 ^ product as u64) as usize
    }

    fn bytes(self) -> ([u8; 16], usize) {
        let value = u128::from(self.0) | (u128::from(self.1) << 64);
        (value.to_le_bytes(), (self.1 >> 56) as usize)
    }
}

pub struct WordTable<'a, V> {
    slots: Vec<(Key, V)>,
    used: usize,
    long: HashMap<&'a [u8], V>,
}

impl<'a, V: Copy + Default> WordTable<'a, V> {
    pub fn new() -> Self {
        WordTable {
            slots: vec![(EMPTY, V::default()); 1 << 12],
            used: 0,
            long: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.used + self.long.len()
    }

    /// The place of a key, or the empty slot where it belongs.
    #[inline(always)]
    fn find(slots: &[(Key, V)], key: Key) -> usize {
        let mask = slots.len() - 1;
        let mut at = key.hash() & mask;
        while slots[at].0 != key && slots[at].0 != EMPTY {
            at = (at + 1) & mask;
        }
        at
    }

    fn grow(&mut self) {
        let mut slots = vec![(EMPTY, V::default()); 2 * self.slots.len()];
        for &(key, value) in self.slots.iter().filter(|(key, _)| *key != EMPTY) {
            let at = Self::find(&slots, key);
            slots[at] = (key, value);
        }
        self.slots = slots;
    }

    #[inline(always)]
    fn entry(&mut self, key: Key, make: impl FnOnce() -> V) -> &mut V {
        let mut at = Self::find(&self.slots, key);
        if self.slots[at].0 == EMPTY {
            if 2 * self.used >= self.slots.len() {
                self.grow();
                at = Self::find(&self.slots, key);
            }
            self.used += 1;
            self.slots[at] = (key, make());
        }
        &mut self.slots[at].1
    }

    /// The value of the word that is the first `length` bytes of `text`, made
    /// by `make` when the word is new.
    #[inline(always)]
    pub fn get_or_insert(
        &mut self,
        text: &'a [u8],
        length: usize,
        make: impl FnOnce() -> V,
    ) -> &mut V {
        if length <= LONGEST {
            self.entry(Key::new(text, length), make)
        } else {
            self.long.entry(&text[..length]).or_insert_with(make)
        }
    }

    /// Calls `take` for each word and its value.
    pub fn for_each(&self, mut take: impl FnMut(&[u8], V)) {
        for (key, value) in self.slots.iter().filter(|(key, _)| *key != EMPTY) {
            let (bytes, length) = key.bytes();
            take(&bytes[..length], *value);
        }
        for (word, value) in &self.long {
            take(word, *value);
        }
    }
}

impl WordTable<'_, u64> {
    /// Adds the counts of another table to this one.
    pub fn add(&mut self, other: Self) {
        for &(key, count) in other.slots.iter().filter(|(key, _)| *key != EMPTY) {
            *self.entry(key, || 0) += count;
        }
        for (word, count) in other.long {
            *self.long.entry(word).or_default() += count;
        }
    }
}
