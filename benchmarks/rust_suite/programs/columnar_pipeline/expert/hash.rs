//! Hash tables that give each different key a number, in order of appearance.

use crate::bytes::{put_short, put_varint};

const K1: u64 = 0x9e37_79b9_7f4a_7c15;
const K2: u64 = 0xe703_7ed1_a0b4_28db;
const EMPTY: u32 = u32::MAX;

#[inline(always)]
fn fold(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

/// Four words that together hold all of 8 to 32 bytes. They may overlap, and
/// no length needs a branch of its own.
///
/// # Safety
/// The length must be in that range.
#[inline(always)]
unsafe fn four_words(bytes: &[u8]) -> [u64; 4] {
    debug_assert!((8..=32).contains(&bytes.len()));
    let last = bytes.len() - 8;
    let step = if bytes.len() >= 16 { 8 } else { 0 };
    // SAFETY: a word at `last` or before ends within the bytes.
    [0, step, last - step, last]
        .map(|at| unsafe { bytes.as_ptr().add(at).cast::<u64>().read_unaligned() })
}

/// The same for 4 to 7 bytes in one word.
///
/// # Safety
/// The length must be in that range.
#[inline(always)]
unsafe fn one_word(bytes: &[u8]) -> u64 {
    debug_assert!((4..8).contains(&bytes.len()));
    // SAFETY: both halves end within the bytes.
    let [low, high] = [0, bytes.len() - 4]
        .map(|at| unsafe { bytes.as_ptr().add(at).cast::<u32>().read_unaligned() });
    u64::from(low) | u64::from(high) << 32
}

#[inline(always)]
fn hash_text(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let length = bytes.len();
    let seed = K2 ^ length as u64;
    match length {
        // SAFETY: the length is right.
        8..=32 => {
            let [a, b, c, d] = unsafe { four_words(bytes) };
            fold(a ^ K1, b ^ seed) ^ fold(c ^ K2, d ^ K1)
        }
        // SAFETY: the length is right.
        4..8 => fold(unsafe { one_word(bytes) } ^ K1, seed),
        0..4 => fold(
            bytes
                .iter()
                .fold(0, |all, byte| all << 8 | u64::from(*byte))
                ^ K1,
            seed,
        ),
        _ => {
            let (blocks, last) = bytes.split_at((length - 1) / 32 * 32);
            let blocks = blocks.chunks_exact(32).fold(seed, |hash, block| {
                // SAFETY: a block has 32 bytes.
                let [a, b, c, d] = unsafe { four_words(block) };
                fold(a ^ K1, b ^ hash) ^ fold(c ^ K2, d ^ hash)
            });
            let last = last.iter().fold(0u64, |all, byte| {
                (all.rotate_left(8) ^ u64::from(*byte)).wrapping_mul(K1)
            });
            fold(last ^ K1, blocks)
        }
    }
}

/// Compares short texts without a call.
#[inline(always)]
fn same_text(a: &[u8], b: &[u8]) -> bool {
    let length = a.len();
    if length != b.len() {
        return false;
    }
    match length {
        // SAFETY: both lengths are right.
        8..=32 => unsafe { four_words(a) == four_words(b) },
        // SAFETY: both lengths are right.
        4..8 => unsafe { one_word(a) == one_word(b) },
        _ => a == b,
    }
}

#[inline(always)]
fn prefetch<T>(from: &T) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a prefetch reads nothing that the program can see.
    unsafe {
        use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
        _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(from).cast());
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = from;
}

/// The texts that one step looks up together.
const BATCH: usize = 32;
/// Tables start small, because most keys have few values.
const FIRST_SIZE: usize = 1_024;

#[derive(Clone, Copy)]
struct Slot {
    /// The part of the hash that is used, so a larger table needs no text.
    tag: u32,
    number: u32,
}

/// Numbers different texts. It keeps a copy of each, because those lie close
/// together and the originals do not.
pub struct TextNumbers {
    slots: Vec<Slot>,
    /// The length of each text as a varint, and its bytes.
    entries: Vec<u8>,
    /// Where the bytes of each text start in `entries`, and their number.
    spans: Vec<(usize, usize)>,
}

impl TextNumbers {
    pub fn new() -> Self {
        let empty = Slot {
            tag: 0,
            number: EMPTY,
        };
        TextNumbers {
            slots: vec![empty; FIRST_SIZE],
            entries: Vec::new(),
            spans: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    /// The different texts in order, each as a varint length and its bytes.
    pub fn entries(&self) -> &[u8] {
        &self.entries
    }

    /// The bytes of the text with a number below `len()`.
    #[inline(always)]
    fn bytes(&self, number: u32) -> &[u8] {
        let (start, length) = self.spans[number as usize];
        // SAFETY: `add` made the span, and nothing leaves `entries`.
        unsafe { self.entries.get_unchecked(start..start + length) }
    }

    /// The different texts in order.
    pub fn texts(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.len() as u32).map(|number| self.bytes(number))
    }

    #[inline(always)]
    fn add(&mut self, text: &str) {
        put_varint(&mut self.entries, text.len() as u64);
        self.spans.push((self.entries.len(), text.len()));
        put_short(&mut self.entries, text.as_bytes());
    }

    /// The slot of the text, or the empty one where it belongs.
    #[inline(always)]
    fn find(&self, text: &str, tag: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut at = tag as usize & mask;
        loop {
            let slot = self.slots[at];
            if slot.number == EMPTY
                || (slot.tag == tag && same_text(self.bytes(slot.number), text.as_bytes()))
            {
                return at;
            }
            at = (at + 1) & mask;
        }
    }

    /// Loads what the next texts need before it is used. The table and the
    /// copies are larger than the caches when there are many.
    #[inline(always)]
    fn tag_batch(&self, texts: &[&str], tags: &mut [u32; BATCH]) {
        for (tag, text) in tags.iter_mut().zip(texts) {
            *tag = (hash_text(text) >> 32) as u32;
        }
        if self.slots.len() == FIRST_SIZE {
            return;
        }
        let mask = self.slots.len() - 1;
        for tag in &tags[..texts.len()] {
            prefetch(&self.slots[*tag as usize & mask]);
        }
        for tag in &tags[..texts.len()] {
            let slot = self.slots[*tag as usize & mask];
            if slot.number != EMPTY && slot.tag == *tag {
                if let Some(first) = self.bytes(slot.number).first() {
                    prefetch(first);
                }
            }
        }
    }

    /// The number of each text that has one, and `u32::MAX` for the others.
    pub fn get_all(&self, texts: &[&str]) -> Vec<u32> {
        let mut found = Vec::with_capacity(texts.len());
        let mut tags = [0; BATCH];
        for batch in texts.chunks(BATCH) {
            self.tag_batch(batch, &mut tags);
            found.extend(
                batch
                    .iter()
                    .zip(&tags)
                    .map(|(text, tag)| self.slots[self.find(text, *tag)].number),
            );
        }
        found
    }

    /// The number of each text, which is a new one for a new text.
    pub fn number_all(&mut self, texts: &[&str]) -> Vec<u32> {
        let mut numbers = Vec::with_capacity(texts.len());
        let mut tags = [0; BATCH];
        for batch in texts.chunks(BATCH) {
            self.tag_batch(batch, &mut tags);
            for (text, tag) in batch.iter().zip(&tags) {
                let at = self.find(text, *tag);
                let mut number = self.slots[at].number;
                if number == EMPTY {
                    number = self.len() as u32;
                    self.slots[at] = Slot { tag: *tag, number };
                    self.add(text);
                }
                numbers.push(number);
            }
            if (self.len() + BATCH) * 4 > self.slots.len() * 3 {
                self.grow();
            }
        }
        numbers
    }

    #[cold]
    fn grow(&mut self) {
        let mut slots = vec![
            Slot {
                tag: 0,
                number: EMPTY
            };
            self.slots.len() * 4
        ];
        let mask = slots.len() - 1;
        for slot in self.slots.iter().filter(|slot| slot.number != EMPTY) {
            let mut at = slot.tag as usize & mask;
            while slots[at].number != EMPTY {
                at = (at + 1) & mask;
            }
            slots[at] = *slot;
        }
        self.slots = slots;
    }
}

/// Numbers different integers.
pub struct IntNumbers {
    slots: Vec<(u64, u32)>,
    count: u32,
}

impl IntNumbers {
    pub fn new() -> Self {
        IntNumbers {
            slots: vec![(0, EMPTY); FIRST_SIZE],
            count: 0,
        }
    }

    pub fn count(&self) -> usize {
        self.count as usize
    }

    #[inline(always)]
    fn find(&self, key: u64) -> usize {
        let mask = self.slots.len() - 1;
        let mut at = fold(key ^ K1, K2) as usize & mask;
        loop {
            let (found, number) = self.slots[at];
            if number == EMPTY || found == key {
                return at;
            }
            at = (at + 1) & mask;
        }
    }

    #[inline(always)]
    pub fn get(&self, key: u64) -> Option<u32> {
        let number = self.slots[self.find(key)].1;
        (number != EMPTY).then_some(number)
    }

    #[inline(always)]
    pub fn number(&mut self, key: u64) -> u32 {
        let at = self.find(key);
        if self.slots[at].1 != EMPTY {
            return self.slots[at].1;
        }
        let number = self.count;
        self.slots[at] = (key, number);
        self.count += 1;
        if self.count() * 4 > self.slots.len() * 3 {
            self.grow();
        }
        number
    }

    #[cold]
    fn grow(&mut self) {
        let size = self.slots.len() * 4;
        let old = std::mem::replace(&mut self.slots, vec![(0, EMPTY); size]);
        for (key, number) in old {
            if number != EMPTY {
                let at = self.find(key);
                self.slots[at] = (key, number);
            }
        }
    }
}
