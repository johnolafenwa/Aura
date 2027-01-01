//! Texts as numbers. Every different text of the program is kept once, so a column of
//! texts is a column of their numbers, and two texts are equal when their numbers are.

use std::cell::UnsafeCell;
use std::mem::ManuallyDrop;

const CHUNK: usize = 1 << 16;

#[derive(Clone, Copy)]
struct Word {
    /// The text with zeros behind it, or two hashes of one that has more than 16 bytes.
    key: [u64; 2],
    text: &'static str,
}

struct Texts {
    /// Half of a hash, and below it the number of the text plus 1. 0 is a free place.
    slots: Vec<u64>,
    words: Vec<Word>,
    /// What is left of the last piece of memory.
    free: &'static mut [u8],
}

thread_local! {
    static TEXTS: UnsafeCell<ManuallyDrop<Texts>> = const {
        UnsafeCell::new(ManuallyDrop::new(Texts {
            slots: Vec::new(),
            words: Vec::new(),
            free: &mut [],
        }))
    };
}

fn word(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("eight bytes"))
}

fn mix(a: u64, b: u64) -> u64 {
    let product = u128::from(a ^ 0x9E37_79B9_7F4A_7C15) * u128::from(b ^ 0xE703_7ED1_A0B4_28DB);
    product as u64 ^ (product >> 64) as u64
}

/// The key of a word.
#[inline]
fn key_of(text: &[u8]) -> [u64; 2] {
    let size = text.len();
    if size <= 16 {
        let mut padded = [0; 16];
        padded[..size].copy_from_slice(text);
        return [word(&padded), word(&padded[8..])];
    }
    let mut state = [size as u64, 0];
    let last = &text[size - 16..];
    for part in text[..size - 1].chunks_exact(16).chain([last]) {
        state[0] = mix(word(part) ^ state[0], word(&part[8..]));
        state[1] = mix(word(part) ^ state[1], !word(&part[8..]));
    }
    state
}

/// What `key_of` gives for a part of a text of at most 16 bytes, when 16 bytes can be
/// read there.
#[inline(always)]
fn key_in(text: &[u8], start: usize, size: usize) -> Option<[u64; 2]> {
    let padded = text.get(start..start + 16)?;
    if size > 16 {
        return None;
    }
    let used = |size: usize| match size {
        0 => 0,
        _ => u64::MAX >> (64 - 8 * size),
    };
    Some([
        word(padded) & used(size.min(8)),
        word(&padded[8..]) & used(size.saturating_sub(8)),
    ])
}

/// The upper half says where a text goes. Texts that differ only in their last byte, as
/// numbered ones do, get places next to each other.
#[inline(always)]
fn hash(text: &[u8], key: [u64; 2]) -> u64 {
    let size = text.len();
    if size == 0 || size > 16 {
        return mix(key[0], key[1]);
    }
    let last = u64::from(text[size - 1]);
    let mut start = key;
    start[(size - 1) / 8] ^= last << ((size - 1) % 8 * 8);
    let near = last % 16;
    mix(start[0] ^ (last / 16), start[1]) >> 36 << 36 | near << 32
}

impl Texts {
    fn grow(&mut self) {
        let size = (self.slots.len() * 2).max(1024);
        let old = std::mem::replace(&mut self.slots, vec![0; size]);
        if self.words.is_empty() {
            // The empty text has the number 0, which also stands for a null.
            let empty = Word {
                key: [0; 2],
                text: "",
            };
            self.words.push(empty);
            self.insert_slot(hash(b"", empty.key), 1);
        }
        for slot in old {
            if slot != 0 {
                self.insert_slot(slot, slot as u32);
            }
        }
    }

    fn insert_slot(&mut self, hash: u64, entry: u32) {
        let mask = self.slots.len() - 1;
        let mut place = (hash >> 32) as usize & mask;
        while self.slots[place] != 0 {
            place = (place + 1) & mask;
        }
        self.slots[place] = hash >> 32 << 32 | u64::from(entry);
    }

    fn keep(&mut self, text: &str) -> &'static str {
        if self.free.len() < text.len() {
            self.free = Vec::leak(vec![0; CHUNK.max(text.len())]);
        }
        let (kept, rest) = std::mem::take(&mut self.free).split_at_mut(text.len());
        self.free = rest;
        kept.copy_from_slice(text.as_bytes());
        // SAFETY: these are the bytes of a `str`.
        unsafe { std::str::from_utf8_unchecked(kept) }
    }

    #[inline(always)]
    fn number(&mut self, text: &str, key: [u64; 2]) -> i64 {
        if self.words.len() * 2 >= self.slots.len() {
            self.grow();
        }
        let hash = hash(text.as_bytes(), key);
        let mask = self.slots.len() - 1;
        let mut place = (hash >> 32) as usize & mask;
        loop {
            let slot = self.slots[place];
            if slot == 0 {
                break;
            }
            if slot >> 32 == hash >> 32 {
                let number = slot as u32 - 1;
                let word = &self.words[number as usize];
                let size = text.len();
                // A short text is as its key, but for zeros at its end.
                if word.key == key && word.text.len() == size && (size <= 16 || word.text == text) {
                    return i64::from(number);
                }
            }
            place = (place + 1) & mask;
        }
        let text = self.keep(text);
        self.words.push(Word { key, text });
        let entry = u32::try_from(self.words.len()).expect("fewer than 2^32 texts");
        self.slots[place] = hash >> 32 << 32 | u64::from(entry);
        i64::from(entry) - 1
    }
}

/// The number of a text. It stays the same for the whole run.
#[inline]
pub fn number(text: &str) -> i64 {
    let key = key_of(text.as_bytes());
    // SAFETY: nothing keeps a reference into the table, and no function of it calls
    // code from outside.
    TEXTS.with(|texts| unsafe { (*texts.get()).number(text, key) })
}

/// The number of a part of a text.
#[inline]
pub fn number_in(text: &str, start: usize, end: usize) -> i64 {
    let part = &text[start..end];
    let Some(key) = key_in(text.as_bytes(), start, end - start) else {
        return number(part);
    };
    // SAFETY: as in `number`.
    TEXTS.with(|texts| unsafe { (*texts.get()).number(part, key) })
}

/// The text with a number that `number` gave.
#[inline]
pub fn text(number: i64) -> &'static str {
    // SAFETY: as in `number`.
    TEXTS.with(|texts| unsafe {
        let texts: &Texts = &*texts.get();
        texts
            .words
            .get(number as usize)
            .map_or("", |word| word.text)
    })
}
