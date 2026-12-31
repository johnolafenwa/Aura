//! Hash-indexed storage for `dict` and `set`.
//!
//! Entries live in a `Vec` in insertion order, so iteration, rendering, and
//! snapshots keep the order the language promises. Once a collection holds
//! more than [`INDEX_THRESHOLD`] entries, a hash table or the offset in a run
//! of integer keys gives each position. Lookups, inserts and membership tests take expected
//! constant time instead of a scan. Smaller collections scan, which is faster
//! than hashing for a handful of keys and keeps small JSON objects light.
//!
//! [`hash_value`] agrees with `Value`'s `PartialEq`: equal values always hash
//! the same. Keys whose equality has no cheap structural hash, such as sets,
//! dictionaries, and runtime resources, hash by kind alone and fall back to
//! comparing candidates in one bucket.

use std::collections::TryReserveError;
use std::fmt;
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use triomphe::Arc as EntriesArc;

use hashbrown::HashTable;

#[path = "collection_text_words.rs"]
mod text_words;
#[path = "collection_word_pairs.rs"]
mod word_pairs;

use crate::integer::{IntegerRepresentation, IntegerValue};
use crate::runtime_value::{
    nominal_runtime_base_name, QueueValues, Value, VariantPayloads, DIRECT_RUNTIME_TYPE_FIELD,
};

/// Collections with at most this many entries scan instead of hashing.
pub const INDEX_THRESHOLD: usize = 8;

/// The number of value nodes [`hash_value`] visits. Deeper or larger keys
/// still hash consistently because equal values visit the same prefix.
const HASH_NODE_BUDGET: usize = 64;

/// This process's hash keys, chosen once.
#[inline(always)]
fn hash_keys() -> (u64, u64) {
    static KEYS: OnceLock<(u64, u64)> = OnceLock::new();
    *KEYS.get_or_init(|| {
        // `RandomState` holds random keys it does not expose, so the keys
        // are two of its hashes: as secret and as random as its own.
        let state = RandomState::new();
        (state.hash_one(0u64), state.hash_one(1u64))
    })
}

/// A new hasher for a key, with this process's keys.
#[inline(always)]
fn hash_state() -> KeyedHasher {
    let (k0, k1) = hash_keys();
    KeyedHasher::with_keys(k0, k1)
}

/// The keyed hasher of `dict` and `set` keys: SipHash-1-3, the hash
/// `RandomState` computes, with keys chosen once per process. The standard
/// library's copy is not public, and it hashes a one-word key through the
/// general byte path; this one compresses a word that starts on a word
/// boundary directly, which halves the cost of an integer key.
pub(crate) type KeyedHasher = SipHasher<1, 3>;

/// SipHash with `C` compression and `D` finalization rounds over a byte
/// stream, as the reference describes it. Bytes split across writes hash
/// as one stream.
#[derive(Clone, Debug)]
pub(crate) struct SipHasher<const C: usize, const D: usize> {
    v0: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    /// The bytes after the last whole word, little-endian.
    tail: u64,
    /// How many bytes `tail` holds, below 8.
    ntail: usize,
    /// How many bytes were written.
    length: usize,
}

impl<const C: usize, const D: usize> SipHasher<C, D> {
    pub(crate) fn with_keys(k0: u64, k1: u64) -> Self {
        Self {
            v0: k0 ^ 0x736f_6d65_7073_6575,
            v1: k1 ^ 0x646f_7261_6e64_6f6d,
            v2: k0 ^ 0x6c79_6765_6e65_7261,
            v3: k1 ^ 0x7465_6462_7974_6573,
            tail: 0,
            ntail: 0,
            length: 0,
        }
    }

    #[inline(always)]
    fn round(&mut self) {
        self.v0 = self.v0.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(13) ^ self.v0;
        self.v0 = self.v0.rotate_left(32);
        self.v2 = self.v2.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(16) ^ self.v2;
        self.v0 = self.v0.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(21) ^ self.v0;
        self.v2 = self.v2.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(17) ^ self.v2;
        self.v2 = self.v2.rotate_left(32);
    }

    #[inline(always)]
    fn compress(&mut self, word: u64) {
        self.v3 ^= word;
        for _ in 0..C {
            self.round();
        }
        self.v0 ^= word;
    }

    /// The last word of a stream of `length` bytes that ends with the
    /// bytes in `tail`, hashed in.
    #[inline(always)]
    fn finish_with(mut self, tail: u64, length: usize) -> u64 {
        self.compress(((length as u64 & 0xff) << 56) | tail);
        self.v2 ^= 0xff;
        for _ in 0..D {
            self.round();
        }
        self.v0 ^ self.v1 ^ self.v2 ^ self.v3
    }

    /// The hash of `bytes` written to a new hasher in one `write`, without
    /// the state a stream keeps between writes.
    #[inline(always)]
    pub(crate) fn hash_bytes(k0: u64, k1: u64, bytes: &[u8]) -> u64 {
        let mut state = Self::with_keys(k0, k1);
        let mut words = bytes.chunks_exact(8);
        for chunk in &mut words {
            state.compress(u64::from_le_bytes(
                chunk.try_into().expect("an 8-byte chunk"),
            ));
        }
        state.finish_with(short_tail(words.remainder()), bytes.len())
    }

    /// The hash of `word` written to a new hasher with `write_u64`.
    #[inline(always)]
    pub(crate) fn hash_word(k0: u64, k1: u64, word: u64) -> u64 {
        let mut state = Self::with_keys(k0, k1);
        state.compress(word);
        state.finish_with(0, 8)
    }
}

/// Up to 7 bytes, little-endian, as [`load_tail`] reads them, in at most
/// three loads instead of one per byte.
#[inline(always)]
fn short_tail(rest: &[u8]) -> u64 {
    let len = rest.len();
    debug_assert!(len < 8);
    if len >= 4 {
        let low = u32::from_le_bytes(rest[..4].try_into().expect("four bytes"));
        let high = u32::from_le_bytes(rest[len - 4..].try_into().expect("four bytes"));
        u64::from(low) | (u64::from(high) << (8 * (len - 4)))
    } else if len > 0 {
        // Bytes 0, len / 2 and len - 1 are every byte of a 1 to 3 byte
        // tail, and the ones that coincide hold the same bits.
        u64::from(rest[0])
            | (u64::from(rest[len / 2]) << (8 * (len / 2)))
            | (u64::from(rest[len - 1]) << (8 * (len - 1)))
    } else {
        0
    }
}

/// Up to 7 bytes of `bytes` from `start`, little-endian.
#[inline(always)]
fn load_tail(bytes: &[u8], start: usize, len: usize) -> u64 {
    debug_assert!(len < 8);
    let mut word = 0u64;
    for (index, byte) in bytes[start..start + len].iter().enumerate() {
        word |= u64::from(*byte) << (8 * index);
    }
    word
}

impl<const C: usize, const D: usize> Hasher for SipHasher<C, D> {
    fn write(&mut self, bytes: &[u8]) {
        let length = bytes.len();
        self.length = self.length.wrapping_add(length);
        let mut start = 0;
        if self.ntail != 0 {
            let needed = 8 - self.ntail;
            let fill = needed.min(length);
            self.tail |= load_tail(bytes, 0, fill) << (8 * self.ntail);
            if length < needed {
                self.ntail += length;
                return;
            }
            let word = self.tail;
            self.compress(word);
            self.tail = 0;
            self.ntail = 0;
            start = needed;
        }
        let mut words = bytes[start..].chunks_exact(8);
        for chunk in &mut words {
            let word = u64::from_le_bytes(chunk.try_into().expect("an 8-byte chunk"));
            self.compress(word);
        }
        let rest = words.remainder();
        self.tail = load_tail(rest, 0, rest.len());
        self.ntail = rest.len();
    }

    #[inline]
    fn write_u64(&mut self, word: u64) {
        if self.ntail == 0 {
            self.length = self.length.wrapping_add(8);
            self.compress(word);
        } else {
            self.write(&word.to_le_bytes());
        }
    }

    #[inline]
    fn write_i64(&mut self, word: i64) {
        self.write_u64(word as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut state = self.clone();
        let last = ((self.length as u64 & 0xff) << 56) | self.tail;
        state.compress(last);
        state.v2 ^= 0xff;
        for _ in 0..D {
            state.round();
        }
        state.v0 ^ state.v1 ^ state.v2 ^ state.v3
    }
}

/// A hash of `value` that agrees with `Value`'s equality.
pub fn hash_value(value: &Value) -> u64 {
    // A scalar or `str` key, the common case, hashes with one write. The
    // walk below hashes every other key, so the two never meet: equal
    // values are of one kind and take the same path.
    let mut root = value;
    while let Value::Union(union) = root {
        root = &union.payload;
    }
    match root {
        Value::String(text) => return hash_str(text.as_str()),
        Value::Int(integer) => {
            // An integer that fits in `i64`, as nearly all do, hashes as
            // `hash_i64` does. A wider one takes the general hasher.
            let narrow = match integer.representation() {
                IntegerRepresentation::Signed(wide) => i64::try_from(wide).ok(),
                IntegerRepresentation::Unsigned(wide) => i64::try_from(wide).ok(),
            };
            if let Some(word) = narrow {
                return hash_i64(word);
            }
            let mut hasher = hash_state();
            write_integer(integer, &mut hasher);
            return hasher.finish();
        }
        Value::Float(float) => {
            let (k0, k1) = hash_keys();
            return KeyedHasher::hash_word(k0, k1, float_word(*float));
        }
        Value::Bool(flag) => {
            let (k0, k1) = hash_keys();
            return KeyedHasher::hash_bytes(k0, k1, &[u8::from(*flag)]);
        }
        Value::Tuple(tuple) => {
            if let Some(hash) = hash_integer_tuple(&tuple.elements) {
                return hash;
            }
        }
        _ => {}
    }
    let mut hasher = hash_state();
    let mut budget = HASH_NODE_BUDGET;
    hash_nodes(root, &mut hasher, &mut budget);
    hasher.finish()
}

/// The most elements a tuple hashed by [`hash_words`] has, which is the
/// most generated code passes as words.
const MAX_HASHED_WORDS: usize = 8;

/// What [`hash_value`] gives for a tuple of the integers `words`, at most
/// [`MAX_HASHED_WORDS`] of them: the keyed hash of the words alone, as Rust
/// hashes such a tuple. A dict's tuple keys have one length, and the length
/// is part of the hash.
#[inline(always)]
fn hash_words(words: impl ExactSizeIterator<Item = i64>) -> u64 {
    let (k0, k1) = hash_keys();
    let mut state = KeyedHasher::with_keys(k0, k1);
    let bytes = 8 * words.len();
    for word in words {
        state.compress(word as u64);
    }
    state.finish_with(0, bytes)
}

/// `value` when it is an integer that fits in `i64`, of any width.
#[inline(always)]
fn narrow_integer(value: &Value) -> Option<i64> {
    let mut value = value;
    while let Value::Union(union) = value {
        value = &union.payload;
    }
    match value {
        Value::Int(integer) => match integer.representation() {
            IntegerRepresentation::Signed(wide) => i64::try_from(wide).ok(),
            IntegerRepresentation::Unsigned(wide) => i64::try_from(wide).ok(),
        },
        _ => None,
    }
}

/// The hash of a tuple of `elements` when each is an integer that fits in
/// `i64`. Any other tuple takes the general walk. Equal tuples hold equal
/// integers, so the two never meet.
fn hash_integer_tuple(elements: &[Value]) -> Option<u64> {
    if elements.is_empty() || elements.len() > MAX_HASHED_WORDS {
        return None;
    }
    let mut words = [0; MAX_HASHED_WORDS];
    for (word, element) in words.iter_mut().zip(elements) {
        *word = narrow_integer(element)?;
    }
    Some(hash_words(words[..elements.len()].iter().copied()))
}

/// What [`hash_value`] gives for a tuple of the scalars `elements`, of which
/// there are fewer than [`HASH_NODE_BUDGET`].
fn hash_scalar_tuple(elements: &[Value]) -> u64 {
    if let Some(hash) = hash_integer_tuple(elements) {
        return hash;
    }
    let mut hasher = hash_state();
    let tuple = Value::Tuple(crate::runtime_value::TupleValue {
        element_types: Vec::new(),
        elements: Vec::new(),
    });
    std::mem::discriminant(&tuple).hash(&mut hasher);
    elements.len().hash(&mut hasher);
    for element in elements {
        let scalar = hash_scalar(element, &mut hasher);
        debug_assert!(scalar, "a tuple key's words are scalars");
    }
    hasher.finish()
}

/// Whether `candidate` is a tuple that holds `elements`.
fn key_is_tuple(candidate: &Value, elements: &[Value]) -> bool {
    let mut candidate = candidate;
    while let Value::Union(union) = candidate {
        candidate = &union.payload;
    }
    matches!(candidate, Value::Tuple(tuple)
        if tuple.elements.len() == elements.len()
            && tuple.elements.iter().zip(elements).all(|(held, key)| key_equals(held, key)))
}

/// Whether `candidate` is a tuple that holds the integers `words`.
fn key_is_words(candidate: &Value, words: &[i64]) -> bool {
    let mut candidate = candidate;
    while let Value::Union(union) = candidate {
        candidate = &union.payload;
    }
    matches!(candidate, Value::Tuple(tuple)
        if tuple.elements.len() == words.len()
            && tuple.elements.iter().zip(words).all(|(held, word)| key_is_i64(held, *word)))
}

/// Hashes `root` and everything it holds, depth first, visiting at most
/// `budget` nodes.
fn hash_nodes(root: &Value, hasher: &mut impl Hasher, budget: &mut usize) {
    let mut pending = vec![root];
    while let Some(mut value) = pending.pop() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        // Union equality compares active payloads, and a bare member equals
        // a union holding it, so a union hashes as its payload.
        while let Value::Union(union) = value {
            value = &union.payload;
        }
        if hash_scalar(value, hasher) {
            continue;
        }
        std::mem::discriminant(value).hash(hasher);
        match value {
            Value::String(text) => text.hash(hasher),
            Value::Duration(nanoseconds) => nanoseconds.hash(hasher),
            Value::Range(range) => {
                range.start.hash(hasher);
                range.end.hash(hasher);
                range.step.hash(hasher);
            }
            Value::ModuleNamespace(namespace) => namespace.path.hash(hasher),
            Value::Function(function) => function.name.hash(hasher),
            Value::Tuple(tuple) => {
                tuple.elements.len().hash(hasher);
                pending.extend(tuple.elements.iter().rev());
            }
            Value::Vec(vector) => {
                vector.elements.len().hash(hasher);
                match vector.elements.value_refs() {
                    Some(values) => pending.extend(values.rev()),
                    None => {
                        // The elements would be the next nodes visited, so
                        // hashing each here in order, scalars in one write
                        // and records kept in place as their values,
                        // matches hashing the same list of `Value`s.
                        for element in &vector.elements {
                            if *budget == 0 {
                                break;
                            }
                            if hash_scalar(&element, hasher) {
                                *budget -= 1;
                            } else {
                                hash_nodes(&element, hasher, budget);
                            }
                        }
                    }
                }
            }
            Value::Instance(instance) => {
                nominal_runtime_base_name(&instance.class_name).hash(hasher);
                if let Some(queue) = QueueValues::of(instance) {
                    // Equal queues may be split differently between their
                    // two lists, so the values are hashed front to back.
                    queue.len().hash(hasher);
                    for value in queue.iter() {
                        if *budget == 0 {
                            break;
                        }
                        hash_nodes(&value, hasher, budget);
                    }
                    continue;
                }
                if instance.fields.typed().is_some() {
                    // The fields would be the next nodes visited, so hashing
                    // each here, in order, after the names, matches hashing
                    // the same instance with its fields in a map. A field
                    // read out of the layout has nothing to borrow from.
                    for (name, _) in instance.fields.iter() {
                        name.hash(hasher);
                    }
                    for (_, field) in instance.fields.iter() {
                        if *budget == 0 {
                            break;
                        }
                        hash_nodes(&field, hasher, budget);
                    }
                    continue;
                }
                let fields = instance.fields.map();
                for (name, field) in fields.iter().rev() {
                    if name.as_str() != DIRECT_RUNTIME_TYPE_FIELD {
                        pending.push(field);
                    }
                }
                for name in fields.keys() {
                    if name.as_str() != DIRECT_RUNTIME_TYPE_FIELD {
                        name.hash(hasher);
                    }
                }
            }
            Value::EnumVariant(variant) => {
                nominal_runtime_base_name(&variant.enum_name).hash(hasher);
                variant.variant_name.hash(hasher);
                variant.payloads.len().hash(hasher);
                if let VariantPayloads::Values(payloads) = &variant.payloads {
                    pending.extend(payloads.iter().rev());
                    continue;
                }
                // The payloads would be the next nodes visited, so hashing
                // each here, in order, matches hashing the same variant with
                // its payloads as values. A payload read out of the layout
                // has nothing to borrow from.
                for payload in variant.payloads.iter() {
                    if *budget == 0 {
                        break;
                    }
                    hash_nodes(&payload, hasher, budget);
                }
            }
            // Set and dict equality ignore order, so only the size is a
            // structural hash. Every other kind hashes by kind alone.
            Value::Set(set) => set.elements.len().hash(hasher),
            Value::Map(map) => map.entries.len().hash(hasher),
            _ => {}
        }
    }
}

/// [`hash_value`] of a `str` value holding `text`, without building one.
#[inline]
pub fn hash_str(text: &str) -> u64 {
    let (k0, k1) = hash_keys();
    KeyedHasher::hash_bytes(k0, k1, text.as_bytes())
}

/// [`hash_value`] of an integer value equal to `integer`, of any width,
/// without building one.
#[inline]
pub fn hash_i64(integer: i64) -> u64 {
    let (k0, k1) = hash_keys();
    KeyedHasher::hash_word(k0, k1, integer as u64)
}

thread_local! {
    /// The last `int64` key a lookup on this thread hashed and did not
    /// find, with its hash. A miss is nearly always followed by an insert
    /// of the same key (`if k not in d: d[k] = v`), which then takes the
    /// hash from here instead of hashing again. The hash of an integer
    /// depends on the integer and this process's keys alone, so the pair
    /// stays true whatever happens to any collection in between.
    static MISSED_I64: std::cell::Cell<Option<(i64, u64)>> =
        const { std::cell::Cell::new(None) };
}

/// Remembers that a lookup of `integer`, which hashes to `hash`, missed.
#[inline(always)]
fn remember_missed_i64(integer: i64, hash: u64) {
    MISSED_I64.with(|missed| missed.set(Some((integer, hash))));
}

/// [`hash_i64`], taken from the last missed lookup when it was of
/// `integer`.
#[inline(always)]
fn hash_i64_after_miss(integer: i64) -> u64 {
    match MISSED_I64.with(std::cell::Cell::get) {
        Some((missed, hash)) if missed == integer => hash,
        _ => hash_i64(integer),
    }
}

/// Writes an integer key as one word. Integers of different widths compare
/// equal when their values do, so the word depends on the value alone: a
/// value that fits in `i64` writes that `i64`, and any other value writes
/// its 128 bits.
#[inline(always)]
fn write_integer(integer: &IntegerValue, hasher: &mut impl Hasher) {
    match integer.representation() {
        IntegerRepresentation::Signed(wide) => match i64::try_from(wide) {
            Ok(word) => hasher.write_i64(word),
            Err(_) => hasher.write_u128(wide as u128),
        },
        IntegerRepresentation::Unsigned(wide) => match i64::try_from(wide) {
            Ok(word) => hasher.write_i64(word),
            Err(_) => hasher.write_u128(wide),
        },
    }
}

/// The word a `float` key hashes as. `0.0 == -0.0`, so both are zero. NaN
/// never equals anything, so its bits are as good as any word.
fn float_word(float: f64) -> u64 {
    if float == 0.0 {
        0
    } else {
        float.to_bits()
    }
}

/// Whether `key` is an integer equal to `integer`. A union equals its
/// active member.
fn key_is_i64(mut key: &Value, integer: i64) -> bool {
    while let Value::Union(union) = key {
        key = &union.payload;
    }
    let Value::Int(key) = key else {
        return false;
    };
    match key.representation() {
        IntegerRepresentation::Signed(wide) => wide == i128::from(integer),
        IntegerRepresentation::Unsigned(wide) => integer >= 0 && wide == integer as u128,
    }
}

/// Whether `key` equals a `str` value holding `text`. A union equals its
/// active member.
fn key_is_str(mut key: &Value, text: &str) -> bool {
    while let Value::Union(union) = key {
        key = &union.payload;
    }
    matches!(key, Value::String(key) if short_bytes_eq(key.as_bytes(), text.as_bytes()))
}

/// `candidate == key`, with the common `str` and integer keys compared
/// inline instead of through `Value`'s whole equality.
#[inline(always)]
fn key_equals(candidate: &Value, key: &Value) -> bool {
    match (candidate, key) {
        (Value::String(candidate), Value::String(key)) => {
            short_bytes_eq(candidate.as_bytes(), key.as_bytes())
        }
        (Value::Int(candidate), Value::Int(key)) => candidate == key,
        _ => candidate == key,
    }
}

/// Whether `candidate` equals `key`, a `str` value holding `bytes`. Only a
/// union candidate takes the general equality.
#[inline(always)]
fn key_has_bytes(candidate: &Value, bytes: &[u8], key: &Value) -> bool {
    match candidate {
        Value::String(candidate) => short_bytes_eq(candidate.as_bytes(), bytes),
        Value::Union(_) => key_equals(candidate, key),
        _ => false,
    }
}

/// The small collection keeps one byte per slot for inline name lookups.
/// Only the byte of a possible match is tested in parallel. Every hit
/// still compares the full key, and a collision takes the ordinary scan.
#[derive(Clone, Debug)]
struct Small<T> {
    entries: Vec<T>,
    names: [u8; INDEX_THRESHOLD],
}

impl<T> Deref for Small<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Vec<T> {
        &self.entries
    }
}

impl<T> Default for Small<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            names: [0; INDEX_THRESHOLD],
        }
    }
}

impl<T> Small<T> {
    /// The first slot with this byte. Subtract one from each byte and
    /// look for a high bit that went from zero to one. A borrow can set
    /// extra bits after the first match, never before it. The first
    /// candidate thus preserves insertion order even for duplicate keys.
    #[inline(always)]
    fn first_name(&self, short: crate::text::ShortBytes) -> Option<usize> {
        let different = u64::from_le_bytes(self.names) ^ u64::from_ne_bytes([short.hint_byte(); 8]);
        let hits =
            different.wrapping_sub(0x0101_0101_0101_0101) & !different & 0x8080_8080_8080_8080;
        let slot = hits.trailing_zeros() as usize / 8;
        (slot < self.entries.len()).then_some(slot)
    }
}

impl<T: Keyed> Small<T> {
    fn from_entries(entries: Vec<T>) -> Self {
        let mut names = [0; INDEX_THRESHOLD];
        for (tag, entry) in names.iter_mut().zip(&entries) {
            *tag = Self::name(entry.key());
        }
        Self { entries, names }
    }

    fn name(mut key: &Value) -> u8 {
        while let Value::Union(union) = key {
            key = &union.payload;
        }
        match key {
            Value::String(text) => text.short_bytes().map_or(0, |name| name.hint_byte()),
            _ => 0,
        }
    }

    fn push(&mut self, entry: T) {
        // One extra entry may be pushed just before promotion.
        if let Some(tag) = self.names.get_mut(self.entries.len()) {
            *tag = Self::name(entry.key());
        }
        self.entries.push(entry);
    }

    fn remove(&mut self, slot: usize) -> T {
        let removed = self.entries.remove(slot);
        self.names.copy_within(slot + 1.., slot);
        self.names[INDEX_THRESHOLD - 1] = 0;
        removed
    }

    /// An exact hit without visiting another entry or resolving a union.
    /// A collision is inconclusive and falls back to the full lookup.
    #[inline(always)]
    fn inline_slot(&self, key: &Value) -> Option<usize> {
        let Value::String(text) = key else {
            return None;
        };
        let short = text.inline_short_bytes()?;
        let slot = self.first_name(short)?;
        let Value::String(candidate) = self.entries.get(slot)?.key() else {
            return None;
        };
        candidate.inline_has_short_bytes(short)?.then_some(slot)
    }
}

/// `a == b`, comparing up to sixteen bytes in two overlapping words
/// instead of calling `memcmp`. Keys, enum names, and variant names are
/// mostly short.
#[inline(always)]
pub(crate) fn short_bytes_eq(a: &[u8], b: &[u8]) -> bool {
    fn word<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
        bytes[at..at + N].try_into().expect("in range")
    }
    let len = a.len();
    if len != b.len() {
        return false;
    }
    match len {
        0 => true,
        1..=3 => a[0] == b[0] && a[len / 2] == b[len / 2] && a[len - 1] == b[len - 1],
        4..=7 => {
            word::<4>(a, 0) == word::<4>(b, 0) && word::<4>(a, len - 4) == word::<4>(b, len - 4)
        }
        8..=16 => {
            word::<8>(a, 0) == word::<8>(b, 0) && word::<8>(a, len - 8) == word::<8>(b, len - 8)
        }
        _ => a == b,
    }
}

/// Hashes an `int`, `float`, or `bool` value and returns true, or returns
/// false for any other value.
#[inline(always)]
fn hash_scalar(value: &Value, hasher: &mut impl Hasher) -> bool {
    match value {
        Value::Int(integer) => {
            std::mem::discriminant(value).hash(hasher);
            integer.hash(hasher);
        }
        Value::Float(float) => {
            std::mem::discriminant(value).hash(hasher);
            float_word(*float).hash(hasher);
        }
        Value::Bool(flag) => {
            std::mem::discriminant(value).hash(hasher);
            flag.hash(hasher);
        }
        _ => return false,
    }
    true
}

/// What a stored entry exposes as its key.
pub trait Keyed {
    fn key(&self) -> &Value;

    /// Whether dropping the entry frees nothing, so a collection that lets
    /// go of many entries may skip their drop.
    fn holds_nothing_to_free(&self) -> bool;
}

/// Whether `value` is a scalar held in place, which has nothing to free.
#[inline(always)]
fn is_plain_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Duration(_) | Value::Unit
    )
}

impl Keyed for Value {
    fn key(&self) -> &Value {
        self
    }

    #[inline(always)]
    fn holds_nothing_to_free(&self) -> bool {
        is_plain_scalar(self)
    }
}

impl Keyed for (Value, Value) {
    fn key(&self) -> &Value {
        &self.0
    }

    #[inline(always)]
    fn holds_nothing_to_free(&self) -> bool {
        is_plain_scalar(&self.0) && is_plain_scalar(&self.1)
    }
}

/// Drops every entry in `slots` and leaves it empty with its room, without
/// a call for an entry that holds nothing to free, such as an `int64` key
/// with an `int64` value: a cleared dict of integers lets go of each of
/// them in a test or two.
fn clear_slots<T: Keyed>(slots: &mut Vec<Option<T>>) {
    let len = slots.len();
    let base = slots.as_mut_ptr();
    // SAFETY: the length is zero before any entry drops, so an entry whose
    // drop panics leaves the ones after it leaked, never dropped twice.
    // Each of the first `len` slots is initialized and read once here.
    unsafe {
        slots.set_len(0);
        for index in 0..len {
            let slot = base.add(index);
            if !(*slot).as_ref().is_some_and(Keyed::holds_nothing_to_free) {
                std::ptr::drop_in_place(slot);
            }
        }
    }
}

/// Insertion-ordered entries with a hash index over their keys.
///
/// Reads go through [`Self::iter`], [`Self::len`], and the lookup methods.
/// Mutation goes through methods that keep the index current, so a key can
/// never change in place.
///
/// A small collection is a `Vec`. A large one keeps its entries and index
/// together. Either sits behind an `Arc`, so a clone shares the storage and
/// the first write through a shared handle copies it. Reads never copy.
///
/// [`Self::remove`] takes expected constant time and keeps the order of the
/// rest, as CPython's `dict` does: a large collection leaves a hole in the
/// removed entry's slot instead of shifting every later entry, and packs
/// its slots again once holes make up more than half of them.
#[derive(Debug)]
pub struct IndexedEntries<T> {
    storage: Storage<T>,
}

#[derive(Debug)]
enum Storage<T> {
    // Eager entries have only strong owners. A write to unique storage
    // needs one acquire load, even when every lookup and store takes its
    // own lock. Snapshots and transfers still share immutable storage.
    Small(EntriesArc<Small<T>>),
    Large(EntriesArc<Large<T>>),
    /// The entries of an object in a parsed JSON document's tape, made
    /// values the first time a read needs them as values. A write first
    /// takes them as eager storage of its own.
    Lazy(Arc<LazyEntries<T>>),
    /// Two immutable ordered sets and the exact selection of new right-hand slots.
    Union(Arc<UnionEntries<T>>),
    /// Direct integer keys and values, materialized on a generic read.
    Words(EntriesArc<word_pairs::Words<T>>),
    /// String keys and int64 values stored together in the hash table.
    TextWords(EntriesArc<text_words::TextWords<T>>),
}

/// Entries held as values: what a tape's entries become. `Storage` has the
/// same two forms beside `Lazy`, so a read of a dict that never came from a
/// tape tests its form once.
#[derive(Debug)]
enum Eager<T> {
    Small(EntriesArc<Small<T>>),
    Large(EntriesArc<Large<T>>),
}

impl<T> Eager<T> {
    /// The same storage, shared.
    fn share(&self) -> Self {
        match self {
            Self::Small(entries) => Self::Small(EntriesArc::clone(entries)),
            Self::Large(large) => Self::Large(EntriesArc::clone(large)),
        }
    }

    fn by_ref(&self) -> EagerRef<'_, T> {
        match self {
            Self::Small(entries) => EagerRef::Small(entries),
            Self::Large(large) => EagerRef::Large(large),
        }
    }

    fn into_storage(self) -> Storage<T> {
        match self {
            Self::Small(entries) => Storage::Small(entries),
            Self::Large(large) => Storage::Large(large),
        }
    }
}

/// The storage a read sees (see [`IndexedEntries::eager`]).
enum EagerRef<'a, T> {
    Small(&'a EntriesArc<Small<T>>),
    Large(&'a EntriesArc<Large<T>>),
}

/// The storage a write sees (see [`IndexedEntries::eager_mut`]).
enum EagerMut<'a, T> {
    Small(&'a mut EntriesArc<Small<T>>),
    Large(&'a mut EntriesArc<Large<T>>),
}

/// See [`Storage::Lazy`].
#[derive(Debug)]
struct LazyEntries<T> {
    source: crate::json_tape::JsonNode,
    build: fn(&crate::json_tape::JsonNode) -> Eager<T>,
    realized: OnceLock<Eager<T>>,
}

impl<T> LazyEntries<T> {
    fn realized(&self) -> &Eager<T> {
        self.realized.get_or_init(|| (self.build)(&self.source))
    }

    /// Kept out of line, so a read of entries that are already values
    /// pays for one test of their form and no call.
    #[cold]
    #[inline(never)]
    fn realized_ref(&self) -> EagerRef<'_, T> {
        self.realized().by_ref()
    }
}

type HashIndex = HashTable<(u64, usize)>;

/// Consecutive integer keys name their own slot until a key moves.
/// Deletion leaves an empty slot that an offset lookup already checks.
/// Only a generic probe or a change of layout needs the hashes.
#[derive(Clone, Debug)]
enum KeyIndex {
    Hashed(HashIndex),
    Consecutive {
        first: i64,
        /// Live entries. The next key is determined by the slot count.
        len: usize,
        hashes: OnceLock<HashIndex>,
    },
}

impl KeyIndex {
    #[cfg(test)]
    fn is_implicit(&self) -> bool {
        matches!(self, Self::Consecutive { hashes, .. } if hashes.get().is_none())
    }

    fn len(&self) -> usize {
        match self {
            Self::Hashed(index) => index.len(),
            Self::Consecutive { len, .. } => *len,
        }
    }

    // Only a checked successor extends the run. Before a write or
    // compaction, each occupied slot still names its original key.
    #[cold]
    fn build<T>(first: i64, len: usize, slots: &[Option<T>]) -> HashIndex {
        let mut table = HashTable::with_capacity(len);
        for (slot, entry) in slots.iter().enumerate() {
            if entry.is_none() {
                continue;
            }
            let hash = hash_i64(first + slot as i64);
            table.insert_unique(hash, (hash, slot), |&(hash, _)| hash);
        }
        debug_assert_eq!(table.len(), len);
        table
    }

    fn table<T>(&self, slots: &[Option<T>]) -> &HashIndex {
        match self {
            Self::Hashed(index) => index,
            Self::Consecutive { first, len, hashes } => {
                hashes.get_or_init(|| Self::build(*first, *len, slots))
            }
        }
    }

    /// A write through the hash table ends the run. Reuse any hashes
    /// built by generic readers.
    fn table_mut<T>(&mut self, slots: &[Option<T>]) -> &mut HashIndex {
        if let Self::Consecutive { first, len, hashes } = self {
            *self = Self::Hashed(
                hashes
                    .take()
                    .unwrap_or_else(|| Self::build(*first, *len, slots)),
            );
        }
        let Self::Hashed(index) = self else {
            unreachable!()
        };
        index
    }
}

#[derive(Clone, Debug)]
struct Large<T> {
    /// The entries in insertion order. A removed entry leaves `None` behind.
    /// The last slot is never a hole.
    slots: Vec<Option<T>>,
    /// An implicit position or `(hash, slot)` for each distinct key.
    index: KeyIndex,
    /// How many slots are holes.
    holes: usize,
    /// The slot the last lookup found, a hint only: a loop that reads the
    /// entries in order, such as `for key in d.keys(): d.lookup(key)`,
    /// finds the next key in the slot after it without hashing.
    cursor: LookupCursor,
    /// Candidates for integer and short string queries. Always compare the key.
    hint_slots: Option<SlotHints>,
    /// Where the last read of an entry by its position found it.
    place: PlaceHint,
}

/// [`Large::place`]: a slot, in the low half, and how many entries lie before
/// it. Every write that moves entries keeps the two in step, so a loop that
/// reads entries by position goes on from the last one instead of counting
/// from the start. Threads that share the entries only read them, and each
/// pair any of them stores is right for all.
#[derive(Debug, Default)]
struct PlaceHint(std::sync::atomic::AtomicU64);

impl Clone for PlaceHint {
    fn clone(&self) -> Self {
        let (before, slot) = self.get();
        let copy = Self::default();
        copy.set(before, slot);
        copy
    }
}

impl PlaceHint {
    /// How many entries lie before a slot, and that slot.
    fn get(&self) -> (usize, usize) {
        let word = self.0.load(std::sync::atomic::Ordering::Relaxed);
        ((word >> 32) as usize, (word & 0xffff_ffff) as usize)
    }

    fn set(&self, before: usize, slot: usize) {
        // Entries past the range of a half are counted from the last place
        // that fits.
        if let (Ok(before), Ok(slot)) = (u32::try_from(before), u32::try_from(slot)) {
            let word = u64::from(before) << 32 | u64::from(slot);
            self.0.store(word, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// [`Large::cursor`]: a word any thread may overwrite, since a wrong hint
/// costs one compare and a stale one is never trusted without one.
///
/// The second word says whether the last lookup that hashed found its key
/// in the few slots after the one before it, which is what a walk in
/// insertion order looks like. A lookup tries the hint only then, so a
/// dict read at keys in any order pays one test for it.
#[derive(Debug, Default)]
struct LookupCursor(
    std::sync::atomic::AtomicUsize,
    std::sync::atomic::AtomicBool,
);

impl Clone for LookupCursor {
    fn clone(&self) -> Self {
        Self(
            std::sync::atomic::AtomicUsize::new(self.get()),
            std::sync::atomic::AtomicBool::new(self.walking()),
        )
    }
}

impl LookupCursor {
    #[inline(always)]
    fn get(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[inline(always)]
    fn set(&self, slot: usize) {
        self.0.store(slot, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether lookups are finding their keys in slot order.
    #[inline(always)]
    fn walking(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Remembers `slot`, which a hashed lookup found, and whether
    /// it lies in the slots the hint would have tried.
    #[inline(always)]
    fn set_hashed(&self, slot: usize) {
        let ahead = slot.wrapping_sub(self.get().wrapping_add(1)) < CURSOR_REACH;
        self.1.store(ahead, std::sync::atomic::Ordering::Relaxed);
        self.set(slot);
    }
}

/// How many slots after the last one found a lookup tries before it hashes.
const CURSOR_REACH: usize = 3;

/// Spread words over 4096 hints by multiplicative indexing. Sixteen
/// further bits usually avoid a load from an unrelated slot.
#[inline(always)]
fn slot_hint(word: u64) -> (usize, u32) {
    let mixed = word.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed >> 52) as usize, (mixed >> 36) as u16 as u32)
}

/// A hint can go stale on deletion or a bucket collision. Always
/// check the complete key in the candidate slot before accepting it.
#[derive(Debug, Clone)]
struct SlotHints(Box<[u32]>);

impl SlotHints {
    fn empty() -> Self {
        Self(vec![0; 4096].into_boxed_slice())
    }

    #[inline(always)]
    fn remember(&mut self, word: u64, slot: usize) {
        debug_assert!(slot < u16::MAX as usize);
        let (bucket, tag) = slot_hint(word);
        self.0[bucket] = (tag << 16) | (slot as u32 + 1);
    }

    #[inline(always)]
    fn candidate(&self, word: u64) -> Option<usize> {
        let (bucket, tag) = slot_hint(word);
        let entry = self.0[bucket];
        (entry != 0 && entry >> 16 == tag).then_some((entry as u16).wrapping_sub(1) as usize)
    }
}

fn hint_word(key: &Value) -> Option<u64> {
    match key {
        Value::String(text) => text.short_bytes().map(|short| short.hint_word()),
        Value::Int(key) => match key.representation() {
            IntegerRepresentation::Signed(wide) => i64::try_from(wide).ok().map(|i| i as u64),
            IntegerRepresentation::Unsigned(wide) => i64::try_from(wide).ok().map(|i| i as u64),
        },
        _ => None,
    }
}

impl<T: Keyed> Large<T> {
    /// An integer store after promotion can replace the initial hash table.
    /// Check the whole prefix once, including keys from generic stores.
    #[cold]
    fn check_sequence(&mut self, key: i64) {
        let len = self.slots.len();
        let Some(first) = key.checked_sub(len as i64) else {
            return;
        };
        if self.slots.iter().enumerate().all(|(i, entry)| {
            entry
                .as_ref()
                .is_some_and(|entry| key_is_i64(entry.key(), first + i as i64))
        }) {
            self.index = KeyIndex::Consecutive {
                first,
                len,
                hashes: OnceLock::new(),
            };
        }
    }

    /// One speculative candidate per bucket. Only insertion updates
    /// these hints, so readers need no locks. The full equality test
    /// below is required even when the short tags match. Packing,
    /// replacement and deletion can all leave a stale slot behind.
    #[inline(always)]
    fn hinted_slot(&self, word: u64) -> Option<usize> {
        self.hint_slots.as_ref()?.candidate(word)
    }

    #[inline(always)]
    fn name_slot(&self, short: crate::text::ShortBytes) -> Option<usize> {
        let slot = self.hinted_slot(short.hint_word())?;
        let entry = self.slots.get(slot)?.as_ref()?;
        match entry.key() {
            Value::String(candidate) if candidate.has_short_bytes(short) => Some(slot),
            _ => None,
        }
    }

    /// Small tables rarely save enough probes to pay for the extra
    /// space. Start with a table at 256 entries and stop at the limit
    /// of a 16-bit slot. The ordinary keyed index always stays current.
    fn note_hint(&mut self, word: u64, slot: usize) {
        if slot >= u16::MAX as usize {
            self.hint_slots = None;
            return;
        }
        if let Some(hints) = &mut self.hint_slots {
            hints.remember(word, slot);
        } else if slot == 255 && self.index.len() == self.slots.len() {
            self.start_hints();
        }
    }

    #[cold]
    fn start_hints(&mut self) {
        let mut hints = SlotHints::empty();
        for (slot, entry) in self.slots.iter().enumerate() {
            if let Some(word) = entry.as_ref().and_then(|entry| hint_word(entry.key())) {
                hints.remember(word, slot);
            }
        }
        self.hint_slots = Some(hints);
    }

    /// The slot and entry of an integer key equal to `integer`, by the same
    /// steps as [`Self::lookup`] written out for that key, so nothing is
    /// called through a closure and the hash is computed in place.
    #[inline(always)]
    fn lookup_i64(&self, integer: i64) -> Option<(usize, &T)> {
        if let KeyIndex::Consecutive { first, .. } = &self.index {
            let slot = usize::try_from(integer.checked_sub(*first)?).ok()?;
            return Some((slot, self.slots.get(slot)?.as_ref()?));
        }
        // The hint is tried only while the keys come in slot order: a
        // lookup at any other key would pay for the try and then hash.
        if self.cursor.walking() && self.index.len() + self.holes == self.slots.len() {
            let start = self.cursor.get().wrapping_add(1);
            for slot in start..self.slots.len().min(start.saturating_add(CURSOR_REACH)) {
                if let Some(entry) = &self.slots[slot] {
                    if key_is_i64(entry.key(), integer) {
                        self.cursor.set(slot);
                        return Some((slot, entry));
                    }
                    break;
                }
            }
        }
        if let Some(slot) = self.hinted_slot(integer as u64) {
            if let Some(Some(entry)) = self.slots.get(slot) {
                if key_is_i64(entry.key(), integer) {
                    return Some((slot, entry));
                }
            }
        }
        let hash = hash_i64(integer);
        // The entry the index names is kept as the probe checks it, so it
        // is neither looked up nor tested again.
        let mut found = None;
        let probed = self
            .index
            .table(&self.slots)
            .find(hash, |&(entry_hash, slot)| {
                if entry_hash != hash {
                    return false;
                }
                match self.slots.get(slot) {
                    Some(Some(entry)) if key_is_i64(entry.key(), integer) => {
                        found = Some((slot, entry));
                        true
                    }
                    _ => false,
                }
            });
        match (probed, found) {
            (Some(_), Some((slot, entry))) => {
                self.cursor.set_hashed(slot);
                Some((slot, entry))
            }
            _ => {
                remember_missed_i64(integer, hash);
                None
            }
        }
    }

    /// The slot of the entry whose key `matches`, where `hash` is the hash
    /// of every such key. It first tries the entry after the one the last
    /// lookup found, skipping a hole or two, and remembers the slot it
    /// finds.
    #[inline(always)]
    fn lookup(
        &self,
        hash: impl FnOnce() -> u64,
        matches: impl Fn(&Value) -> bool,
    ) -> Option<usize> {
        // As in `lookup_i64`, the hint is tried only while the keys come in
        // slot order.
        if self.cursor.walking() && self.index.len() + self.holes == self.slots.len() {
            let start = self.cursor.get().wrapping_add(1);
            for slot in start..self.slots.len().min(start.saturating_add(CURSOR_REACH)) {
                if let Some(entry) = &self.slots[slot] {
                    if matches(entry.key()) {
                        self.cursor.set(slot);
                        return Some(slot);
                    }
                    break;
                }
            }
        }
        let found = self.find_hashed(hash(), |_, entry| matches(entry.key()));
        if let Some(slot) = found {
            self.cursor.set_hashed(slot);
        }
        found
    }
}

impl<T> Large<T> {
    #[inline(always)]
    fn find_hashed(&self, hash: u64, matches: impl Fn(usize, &T) -> bool) -> Option<usize> {
        self.index
            .table(&self.slots)
            .find(hash, |&(entry_hash, slot)| {
                entry_hash == hash
                    && self.slots[slot]
                        .as_ref()
                        .is_some_and(|entry| matches(slot, entry))
            })
            .map(|&(_, slot)| slot)
    }

    /// Takes the entry out of `slot` and leaves a hole. Compute a
    /// missing hash only when there is a table to update.
    fn take_slot(&mut self, slot: usize, hash: Option<u64>) -> T
    where
        T: Keyed,
    {
        let removed = self.slots[slot]
            .take()
            .expect("the index names only slots that hold an entry");
        let table = match &mut self.index {
            KeyIndex::Hashed(index) => Some(index),
            KeyIndex::Consecutive { len, hashes, .. } => {
                *len -= 1;
                hashes.get_mut()
            }
        };
        if let Some(table) = table {
            let hash = hash.unwrap_or_else(|| hash_value(removed.key()));
            if let Ok(found) = table.find_entry(hash, |&(_, candidate)| candidate == slot) {
                found.remove();
            }
        }
        self.holes += 1;
        while let Some(None) = self.slots.last() {
            self.slots.pop();
            self.holes -= 1;
        }
        let (before, place) = self.place.get();
        if place > self.slots.len() {
            self.place = PlaceHint::default();
        } else if slot < place {
            self.place.set(before - 1, place);
        }
        if self.holes * 2 > self.slots.len() {
            self.pack();
        }
        removed
    }

    /// Closes every hole, keeping the order of the entries.
    fn pack(&mut self) {
        let mut index = std::mem::take(self.index.table_mut(&self.slots));
        self.pack_index(&mut index);
        self.index = KeyIndex::Hashed(index);
        self.slots.retain(Option::is_some);
        // Packing renumbers slots. Drop the shortcut in a table with
        // heavy deletion instead of probing stale candidates after every pack.
        self.hint_slots = None;
        self.place = PlaceHint::default();
        self.holes = 0;
    }

    /// Rewrites `index`, an index of these slots, for the same entries
    /// with their holes closed: each slot moves down by the holes before it.
    fn pack_index(&self, index: &mut HashTable<(u64, usize)>) {
        if self.holes == 0 {
            return;
        }
        let mut moved_to = Vec::with_capacity(self.slots.len());
        let mut next = 0;
        for slot in &self.slots {
            moved_to.push(next);
            next += usize::from(slot.is_some());
        }
        for (_, slot) in index.iter_mut() {
            *slot = moved_to[*slot];
        }
    }

    /// The slot of the entry `index` entries from the start.
    fn slot_of(&self, index: usize) -> Option<usize> {
        if self.holes == 0 {
            return (index < self.slots.len()).then_some(index);
        }
        let len = self.slots.len() - self.holes;
        if index + 1 >= len {
            // The last slot is never a hole.
            return (index + 1 == len).then(|| self.slots.len() - 1);
        }
        let (mut before, mut start) = self.place.get();
        if index < before {
            (before, start) = (0, 0);
        }
        let slot = self.slots[start..]
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.is_some())
            .nth(index - before)
            .map(|(offset, _)| start + offset)?;
        self.place.set(index, slot);
        Some(slot)
    }
}

/// An ordered union has a materialized membership selection. Reads borrow
/// the original entries. Later writes to either source detach by the ordinary
/// COW rules. A write to the result gives it private slots and an index.
#[derive(Debug)]
struct UnionEntries<T> {
    left: EntriesArc<Large<T>>,
    right: EntriesArc<Large<T>>,
    added: Vec<u64>,
    len: usize,
    right_end: usize,
    materialize: fn(&Self) -> EntriesArc<Large<T>>,
    realized: OnceLock<EntriesArc<Large<T>>>,
}

impl<T> UnionEntries<T> {
    fn realized(&self) -> &EntriesArc<Large<T>> {
        self.realized.get_or_init(|| (self.materialize)(self))
    }

    fn has_right_slot(&self, slot: usize) -> bool {
        slot < self.right_end && self.added[slot / 64] & (1 << (slot % 64)) != 0
    }

    fn next_right_slot(&self, from: usize) -> Option<usize> {
        if from >= self.right_end {
            return None;
        }
        let index = from / 64;
        let first = self.added[index] & (u64::MAX << (from % 64));
        if first != 0 {
            return Some(index * 64 + first.trailing_zeros() as usize);
        }
        self.added[index + 1..]
            .iter()
            .enumerate()
            .find(|(_, bits)| **bits != 0)
            .map(|(i, bits)| (index + 1 + i) * 64 + bits.trailing_zeros() as usize)
    }

    fn slot(&self, slot: usize) -> Option<&T> {
        if slot < self.left.slots.len() {
            return self.left.slots[slot].as_ref();
        }
        let right = slot - self.left.slots.len();
        if self.has_right_slot(right) {
            self.right.slots[right].as_ref()
        } else {
            None
        }
    }

    fn next_slot(&self, from: usize) -> Option<usize> {
        let offset = self.left.slots.len();
        if from < offset {
            if self.left.holes == 0 {
                return Some(from);
            }
            if let Some(at) = self.left.slots[from..].iter().position(Option::is_some) {
                return Some(from + at);
            }
        }
        self.next_right_slot(from.saturating_sub(offset))
            .map(|s| offset + s)
    }

    fn ordinal(&self, index: usize) -> Option<&T> {
        let count = self.left.slots.len() - self.left.holes;
        if index < count {
            return self.left.slots[self.left.slot_of(index)?].as_ref();
        }
        let mut remaining = index.checked_sub(count)?;
        for (word, mut bits) in self.added.iter().copied().enumerate() {
            let n = bits.count_ones() as usize;
            if remaining < n {
                for _ in 0..remaining {
                    bits &= bits - 1;
                }
                return self.right.slots[word * 64 + bits.trailing_zeros() as usize].as_ref();
            }
            remaining -= n;
        }
        None
    }
}

impl<T: Clone> UnionEntries<T> {
    fn copy_slots(&self) -> Large<T> {
        // Keep the virtual slot numbers: remove may already have probed the
        // union and will use that same slot immediately after detaching.
        let mut result = (*self.left).clone();
        let offset = result.slots.len();
        let additional = self.len - result.index.len();
        let index = result.index.table_mut(&result.slots);
        index.reserve(additional, |&(hash, _)| hash);
        result.slots.reserve(self.right_end);
        for slot in 0..self.right_end {
            let value = if self.has_right_slot(slot) {
                self.right.slots[slot].clone()
            } else {
                None
            };
            result.slots.push(value);
        }
        result.holes = result.slots.len() - self.len;
        for &(hash, slot) in self.right.index.table(&self.right.slots) {
            if self.has_right_slot(slot) {
                index.insert_unique(hash, (hash, offset + slot), |&(hash, _)| hash);
            }
        }
        result
    }
}

/// The entries of a `dict`: key and value pairs.
pub type DictEntries = IndexedEntries<(Value, Value)>;

/// The members of a `set`.
pub type SetElements = IndexedEntries<Value>;

impl<T> Default for IndexedEntries<T> {
    fn default() -> Self {
        Self {
            storage: Storage::Small(EntriesArc::new(Small::default())),
        }
    }
}

impl<T> Clone for IndexedEntries<T> {
    /// Shares the storage. A later write copies it first.
    fn clone(&self) -> Self {
        let storage = match &self.storage {
            Storage::Small(entries) => Storage::Small(EntriesArc::clone(entries)),
            Storage::Large(large) => Storage::Large(EntriesArc::clone(large)),
            Storage::Lazy(lazy) => Storage::Lazy(Arc::clone(lazy)),
            Storage::Words(words) => Storage::Words(EntriesArc::clone(words)),
            Storage::TextWords(words) => Storage::TextWords(EntriesArc::clone(words)),
            Storage::Union(union) => Storage::Union(Arc::clone(union)),
        };
        Self { storage }
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for IndexedEntries<T> {
    /// Compares the entries in order.
    fn eq(&self, other: &Vec<T>) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: Clone> IntoIterator for IndexedEntries<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a, T> IntoIterator for &'a IndexedEntries<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Keyed + Clone> From<Vec<T>> for IndexedEntries<T> {
    /// Wraps entries the caller already holds. When two entries have equal
    /// keys, lookups find the first, as a scan of the same entries would.
    fn from(entries: Vec<T>) -> Self {
        let mut collection = Self {
            storage: Storage::Small(EntriesArc::new(Small::from_entries(entries))),
        };
        collection.rebuild_index();
        collection
    }
}

impl<T: Keyed + Clone> FromIterator<T> for IndexedEntries<T> {
    /// Collects entries the caller already holds, as [`From<Vec<T>>`] does.
    fn from_iter<I: IntoIterator<Item = T>>(entries: I) -> Self {
        Self::from(entries.into_iter().collect::<Vec<_>>())
    }
}

/// The entries of an [`IndexedEntries`] in order.
#[derive(Debug)]
pub struct Iter<'a, T> {
    slots: Slots<'a, T>,
    remaining: usize,
}

#[derive(Debug)]
enum Slots<'a, T> {
    Dense(std::slice::Iter<'a, T>),
    Holes(std::slice::Iter<'a, Option<T>>),
    Union(&'a UnionEntries<T>, std::ops::Range<usize>),
}

impl<T> Clone for Iter<'_, T> {
    fn clone(&self) -> Self {
        let slots = match &self.slots {
            Slots::Dense(entries) => Slots::Dense(entries.clone()),
            Slots::Holes(slots) => Slots::Holes(slots.clone()),
            Slots::Union(union, range) => Slots::Union(union, range.clone()),
        };
        Self {
            slots,
            remaining: self.remaining,
        }
    }
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        let entry = match &mut self.slots {
            Slots::Dense(entries) => entries.next(),
            Slots::Holes(slots) => slots.find_map(Option::as_ref),
            Slots::Union(union, range) => range.find_map(|i| union.slot(i)),
        };
        self.remaining -= usize::from(entry.is_some());
        entry
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<T> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let entry = match &mut self.slots {
            Slots::Dense(entries) => entries.next_back(),
            Slots::Holes(slots) => slots.rev().find_map(Option::as_ref),
            Slots::Union(union, range) => range.rev().find_map(|i| union.slot(i)),
        };
        self.remaining -= usize::from(entry.is_some());
        entry
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

impl<T> IndexedEntries<T> {
    /// The storage, a tape's entries made values first.
    #[inline(always)]
    fn eager(&self) -> EagerRef<'_, T> {
        match &self.storage {
            Storage::Small(entries) => EagerRef::Small(entries),
            Storage::Large(large) => EagerRef::Large(large),
            Storage::Lazy(lazy) => lazy.realized_ref(),
            Storage::Words(words) => words.realized().by_ref(),
            Storage::TextWords(words) => words.realized().by_ref(),
            Storage::Union(union) => EagerRef::Large(union.realized()),
        }
    }

    /// The storage for a write: a tape's entries become storage of this
    /// collection's own, shared with any other handle until it writes.
    #[inline(always)]
    fn eager_mut(&mut self) -> EagerMut<'_, T> {
        if matches!(
            self.storage,
            Storage::Lazy(_) | Storage::Union(_) | Storage::Words(_) | Storage::TextWords(_)
        ) {
            self.take_realized();
        }
        match &mut self.storage {
            Storage::Small(entries) => EagerMut::Small(entries),
            Storage::Large(large) => EagerMut::Large(large),
            Storage::Lazy(_) | Storage::Union(_) | Storage::Words(_) | Storage::TextWords(_) => {
                unreachable!("the entries were made eager")
            }
        }
    }

    /// Replaces a tape's entries with storage of this collection's own.
    #[cold]
    #[inline(never)]
    fn take_realized(&mut self) {
        match &self.storage {
            Storage::Lazy(lazy) => self.storage = lazy.realized().share().into_storage(),
            Storage::Words(words) => self.storage = words.realized().share().into_storage(),
            Storage::TextWords(words) => self.storage = words.realized().share().into_storage(),
            Storage::Union(union) => {
                self.storage = Storage::Large(EntriesArc::clone(union.realized()))
            }
            _ => {}
        }
    }

    fn into_eager(self) -> Eager<T> {
        match self.storage {
            Storage::Small(entries) => Eager::Small(entries),
            Storage::Large(large) => Eager::Large(large),
            Storage::Lazy(lazy) => lazy.realized().share(),
            Storage::Words(words) => words.realized().share(),
            Storage::TextWords(words) => words.realized().share(),
            Storage::Union(union) => Eager::Large(EntriesArc::clone(union.realized())),
        }
    }

    pub fn len(&self) -> usize {
        if let Storage::TextWords(words) = &self.storage {
            return words.len();
        }
        if let Storage::Words(words) = &self.storage {
            return words.len();
        }
        if let Storage::Union(union) = &self.storage {
            return union.len;
        }
        if let Storage::Lazy(lazy) = &self.storage {
            if lazy.realized.get().is_none() {
                return lazy.source.entry_count();
            }
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.len(),
            EagerRef::Large(large) => large.slots.len() - large.holes,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The entries in order.
    pub fn iter(&self) -> Iter<'_, T> {
        if let Storage::Union(union) = &self.storage {
            return Iter {
                slots: Slots::Union(union, 0..union.left.slots.len() + union.right_end),
                remaining: union.len,
            };
        }
        let slots = match self.eager() {
            EagerRef::Small(entries) => Slots::Dense(entries.iter()),
            EagerRef::Large(large) => Slots::Holes(large.slots.iter()),
        };
        Iter {
            slots,
            remaining: self.len(),
        }
    }

    /// The entry `index` entries from the start. Dense collections use direct
    /// indexing. Ordered unions scan the selection bitmap for right-hand entries,
    /// and collections with removed entries go on from the last place read.
    pub fn get(&self, index: usize) -> Option<&T> {
        if let Storage::Union(union) = &self.storage {
            return union.ordinal(index);
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.get(index),
            EagerRef::Large(large) => large
                .slot_of(index)
                .and_then(|slot| large.slots[slot].as_ref()),
        }
    }

    pub fn first(&self) -> Option<&T> {
        self.iter().next()
    }

    pub fn last(&self) -> Option<&T> {
        self.iter().next_back()
    }

    /// The entry in `slot`, as the lookup methods return it.
    ///
    /// # Panics
    ///
    /// Panics when no entry is in `slot`.
    #[inline(always)]
    pub fn at_slot(&self, slot: usize) -> &T {
        // An eager collection's entry is a bounds test away, so that read
        // joins the lookup that found the slot; the rest stays out of line.
        match &self.storage {
            Storage::Small(entries) => {
                if let Some(entry) = entries.get(slot) {
                    return entry;
                }
            }
            Storage::Large(large) => {
                if let Some(Some(entry)) = large.slots.get(slot) {
                    return entry;
                }
            }
            Storage::Lazy(_) | Storage::Union(_) | Storage::Words(_) | Storage::TextWords(_) => {}
        }
        self.at_other_slot(slot)
    }

    /// [`Self::at_slot`] of a tape's or a union's entries, or of a slot
    /// that holds no entry.
    #[inline(never)]
    fn at_other_slot(&self, slot: usize) -> &T {
        if let Storage::Union(union) = &self.storage {
            return union.slot(slot).expect("a probed union slot is live");
        }
        let entry = match self.eager() {
            EagerRef::Small(entries) => entries.get(slot),
            EagerRef::Large(large) => large.slots.get(slot).and_then(Option::as_ref),
        };
        entry.expect("a slot from a lookup holds an entry")
    }

    /// The entry in `slot`, or `None` for a hole or a slot past the end.
    pub fn slot(&self, slot: usize) -> Option<&T> {
        if let Storage::Union(union) = &self.storage {
            return union.slot(slot);
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.get(slot),
            EagerRef::Large(large) => large.slots.get(slot).and_then(Option::as_ref),
        }
    }

    /// The first slot at or after `from` that holds an entry. Walking from
    /// slot 0, each time from the slot after the last one found, visits the
    /// entries in order while the collection is unchanged.
    pub fn next_slot(&self, from: usize) -> Option<usize> {
        if let Storage::Union(union) = &self.storage {
            return union.next_slot(from);
        }
        match self.eager() {
            EagerRef::Small(entries) => (from < entries.len()).then_some(from),
            EagerRef::Large(large) => large
                .slots
                .get(from..)?
                .iter()
                .position(Option::is_some)
                .map(|offset| from + offset),
        }
    }

    /// The slot of the first entry that `matches`, scanning in order.
    pub fn slot_where(&self, mut matches: impl FnMut(&T) -> bool) -> Option<usize> {
        if let Storage::Union(union) = &self.storage {
            return (0..union.left.slots.len() + union.right_end)
                .find(|&i| union.slot(i).is_some_and(&mut matches));
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.iter().position(matches),
            EagerRef::Large(large) => large
                .slots
                .iter()
                .position(|slot| slot.as_ref().is_some_and(&mut matches)),
        }
    }

    /// How many entries fit before the storage grows.
    pub fn capacity(&self) -> usize {
        if let Storage::Union(union) = &self.storage {
            return union.len;
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.capacity(),
            EagerRef::Large(large) => large.slots.capacity() - large.holes,
        }
    }

    /// Whether another handle shares this storage. Entries read from a
    /// tape count as shared, so a write takes a copy first.
    pub fn is_shared(&self) -> bool {
        if matches!(
            self.storage,
            Storage::Lazy(_) | Storage::Union(_) | Storage::Words(_) | Storage::TextWords(_)
        ) {
            return true;
        }
        match self.eager() {
            EagerRef::Small(entries) => !entries.is_unique(),
            EagerRef::Large(large) => !large.is_unique(),
        }
    }

    /// Whether these are the entries of an object in a parsed JSON
    /// document's tape. Every handle shares that storage and none writes
    /// it: a write first takes eager storage of its own. So an entry of
    /// it, once read as a value, stays where it is while a handle lives.
    pub fn is_tape_backed(&self) -> bool {
        matches!(self.storage, Storage::Lazy(_))
    }

    /// The address of the storage, which clones share until a write.
    pub fn as_ptr(&self) -> *const T {
        if let Storage::Union(union) = &self.storage {
            return Arc::as_ptr(union).cast();
        }
        match self.eager() {
            EagerRef::Small(entries) => entries.as_slice().as_ptr(),
            EagerRef::Large(large) => large.slots.as_ptr().cast(),
        }
    }
}

impl<T: Clone> IndexedEntries<T> {
    pub fn into_vec(self) -> Vec<T> {
        if matches!(self.storage, Storage::Union(_)) {
            return self.iter().cloned().collect();
        }
        match self.into_eager() {
            Eager::Small(entries) => EntriesArc::unwrap_or_clone(entries).entries,
            Eager::Large(large) => EntriesArc::unwrap_or_clone(large)
                .slots
                .into_iter()
                .flatten()
                .collect(),
        }
    }

    pub fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        match self.eager_mut() {
            EagerMut::Small(entries) => EntriesArc::make_mut(entries)
                .entries
                .try_reserve(additional),
            EagerMut::Large(large) => EntriesArc::make_mut(large).slots.try_reserve(additional),
        }
    }
}

impl<T: Keyed + Clone> IndexedEntries<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wraps a clone of `source`'s entries, in the same order, reusing its
    /// index instead of hashing every key again.
    pub fn cloned_from(entries: Vec<T>, source: &Self) -> Self {
        match source.eager() {
            EagerRef::Large(large) if entries.len() == source.len() => {
                let mut index = large.index.table(&large.slots).clone();
                large.pack_index(&mut index);
                Self {
                    storage: Storage::Large(EntriesArc::new(Large {
                        slots: entries.into_iter().map(Some).collect(),
                        index: KeyIndex::Hashed(index),
                        holes: 0,
                        cursor: LookupCursor::default(),
                        hint_slots: None,
                        place: PlaceHint::default(),
                    })),
                }
            }
            _ => Self::from(entries),
        }
    }

    /// [`Self::position`] for a caller that looks up keys of small dicts
    /// in a hot path, such as `d[k]` in generated code. For a short inline
    /// string the caller can compare all eight candidate bytes at once.
    #[inline(always)]
    pub fn position_scanning_small(&self, key: &Value) -> Option<usize> {
        // The storage is tested first: a large dict pays one test.
        if let Storage::Small(entries) = &self.storage {
            if let Some(slot) = entries.inline_slot(key) {
                return Some(slot);
            }
        }
        self.position(key)
    }

    /// The slot of the entry whose key equals `key`, for [`Self::at_slot`].
    pub fn position(&self, key: &Value) -> Option<usize> {
        // A `str` key, the common case, takes its bytes once: each entry a
        // small dict scans is then one tag and one length compare, and only
        // a union key needs the general equality.
        if let Value::String(text) = key {
            if let Storage::Small(entries) = &self.storage {
                // A short key, as most are, compares as its length and one
                // word.
                if let Some(short) = text.short_bytes() {
                    let first = entries.first_name(short)?;
                    return entries[first..]
                        .iter()
                        .position(|entry| match entry.key() {
                            Value::String(candidate) => candidate.has_short_bytes(short),
                            Value::Union(_) => key_equals(entry.key(), key),
                            _ => false,
                        })
                        .map(|offset| first + offset);
                }
                let bytes = text.as_bytes();
                return entries
                    .iter()
                    .position(|entry| key_has_bytes(entry.key(), bytes, key));
            }
            return self.position_str(text.as_str());
        }
        // Boxed integer probes keep the same implicit index as direct
        // reads. An integer too wide for i64 cannot belong to the run.
        if let (Value::Int(n), Storage::Large(large)) = (key, &self.storage) {
            if matches!(large.index, KeyIndex::Consecutive { .. }) {
                let value = i64::try_from(n.as_i128()?).ok()?;
                return large.lookup_i64(value).map(|(slot, _)| slot);
            }
        }
        self.lookup(|| hash_value(key), |candidate| key_equals(candidate, key))
    }

    /// [`Self::position`] of a `str` key holding `text`, without building it.
    #[inline]
    pub fn position_str(&self, text: &str) -> Option<usize> {
        if let Storage::Small(entries) = &self.storage {
            if let Some(short) = crate::text::ShortBytes::of(text.as_bytes()) {
                let first = entries.first_name(short)?;
                return entries[first..]
                    .iter()
                    .position(|entry| key_is_str(entry.key(), text))
                    .map(|offset| first + offset);
            }
        }
        if let Storage::Large(large) = &self.storage {
            if large.hint_slots.is_some() {
                if let Some(short) = crate::text::ShortBytes::of(text.as_bytes()) {
                    if let Some(slot) = large.name_slot(short) {
                        return Some(slot);
                    }
                }
            }
        }
        self.lookup(|| hash_str(text), |candidate| key_is_str(candidate, text))
    }

    /// [`Self::position`] of a tuple of the scalars `elements`, without
    /// building it.
    pub fn position_scalar_tuple(&self, elements: &[Value]) -> Option<usize> {
        self.lookup(
            || hash_scalar_tuple(elements),
            |candidate| key_is_tuple(candidate, elements),
        )
    }

    /// [`Self::position`] of a tuple of the integers `words`, from 1 to 8 of
    /// them, without building it.
    pub fn position_words(&self, words: &[i64]) -> Option<usize> {
        self.lookup(
            || hash_words(words.iter().copied()),
            |candidate| key_is_words(candidate, words),
        )
    }

    /// [`Self::position`] of an integer key equal to `integer`, without
    /// building it.
    pub fn position_i64(&self, integer: i64) -> Option<usize> {
        if let Storage::Large(large) = &self.storage {
            return large.lookup_i64(integer).map(|(slot, _)| slot);
        }
        self.lookup(
            || hash_i64(integer),
            |candidate| key_is_i64(candidate, integer),
        )
    }

    /// [`Self::probe`] for a read, which first tries the entry after the
    /// one the last read found, skipping a hole or two, and remembers the
    /// slot it finds.
    #[inline(always)]
    fn lookup(
        &self,
        hash: impl FnOnce() -> u64,
        matches: impl Fn(&Value) -> bool,
    ) -> Option<usize> {
        // The two eager forms, nearly every dict and set, are tested first
        // and once.
        match &self.storage {
            Storage::Small(entries) => entries.iter().position(|entry| matches(entry.key())),
            Storage::Large(large) => large.lookup(hash, matches),
            Storage::Lazy(lazy) => match lazy.realized_ref() {
                EagerRef::Small(entries) => entries.iter().position(|entry| matches(entry.key())),
                EagerRef::Large(large) => large.lookup(hash, matches),
            },
            Storage::Union(_) | Storage::Words(_) | Storage::TextWords(_) => {
                self.probe(hash, matches).0
            }
        }
    }

    /// The slot of the entry whose key `matches`, and the key's hash when
    /// the collection hashed it. A small collection scans and hashes
    /// nothing. `hash` is the hash of every key that `matches`.
    #[inline(always)]
    fn probe(
        &self,
        hash: impl FnOnce() -> u64,
        matches: impl Fn(&Value) -> bool,
    ) -> (Option<usize>, Option<u64>) {
        if let Storage::Union(union) = &self.storage {
            let hash = hash();
            let found = union
                .left
                .find_hashed(hash, |_, entry| matches(entry.key()))
                .or_else(|| {
                    union
                        .right
                        .find_hashed(hash, |slot, entry| {
                            union.has_right_slot(slot) && matches(entry.key())
                        })
                        .map(|right| union.left.slots.len() + right)
                });
            return (found, Some(hash));
        }
        match self.eager() {
            EagerRef::Small(entries) => {
                (entries.iter().position(|entry| matches(entry.key())), None)
            }
            EagerRef::Large(large) => {
                let hash = hash();
                let position = large.find_hashed(hash, |_, entry| matches(entry.key()));
                (position, Some(hash))
            }
        }
    }

    pub fn contains_key(&self, key: &Value) -> bool {
        self.position(key).is_some()
    }

    pub fn find(&self, key: &Value) -> Option<&T> {
        self.position(key).map(|slot| self.at_slot(slot))
    }

    /// The entry in `slot`, for writing.
    fn at_slot_mut(&mut self, slot: usize) -> &mut T {
        let entry = match self.eager_mut() {
            EagerMut::Small(entries) => EntriesArc::make_mut(entries).entries.get_mut(slot),
            EagerMut::Large(large) => EntriesArc::make_mut(large)
                .slots
                .get_mut(slot)
                .and_then(Option::as_mut),
        };
        entry.expect("a slot from a lookup holds an entry")
    }

    /// Appends an entry whose key the caller knows is absent.
    pub fn push_new(&mut self, entry: T) {
        self.push_new_hashed(entry, None);
    }

    /// [`Self::push_new`] with the key's hash when a probe already has it.
    fn push_new_hashed(&mut self, entry: T, hash: Option<u64>) {
        match self.eager_mut() {
            EagerMut::Small(entries) => {
                let entries = EntriesArc::make_mut(entries);
                entries.push(entry);
                if entries.len() > INDEX_THRESHOLD {
                    self.rebuild_index();
                }
            }
            EagerMut::Large(large) => {
                let large = EntriesArc::make_mut(large);
                let slot = large.slots.len();
                let hash = hash.unwrap_or_else(|| hash_value(entry.key()));
                let hint = (slot == 255 || large.hint_slots.is_some())
                    .then(|| hint_word(entry.key()))
                    .flatten();
                let table = large.index.table_mut(&large.slots);
                large.slots.push(Some(entry));
                table.insert_unique(hash, (hash, slot), |&(hash, _)| hash);
                if let Some(word) = hint {
                    large.note_hint(word, slot);
                }
            }
        }
    }

    /// Removes the entry whose key equals `key` in expected constant time,
    /// and keeps the order of the rest. A large collection may keep a hole
    /// where the entry was. [`Self::get`] then counts entries from the last
    /// place it read, so reads in order stay constant time on average.
    pub fn remove(&mut self, key: &Value) -> Option<T> {
        if let (Value::Int(n), Storage::Large(large)) = (key, &self.storage) {
            if matches!(large.index, KeyIndex::Consecutive { .. }) {
                return self.remove_i64(i64::try_from(n.as_i128()?).ok()?);
            }
        }
        let (slot, hash) = self.probe(|| hash_value(key), |candidate| key_equals(candidate, key));
        Some(self.remove_slot(slot?, hash))
    }

    /// [`Self::remove`] of the entry under an integer key equal to
    /// `integer`, without building the key.
    pub fn remove_i64(&mut self, integer: i64) -> Option<T> {
        if let Storage::Large(large) = &self.storage {
            if matches!(large.index, KeyIndex::Consecutive { .. }) {
                let (slot, _) = large.lookup_i64(integer)?;
                return Some(self.remove_slot(slot, None));
            }
        }
        let (slot, hash) = self.probe(
            || hash_i64(integer),
            |candidate| key_is_i64(candidate, integer),
        );
        Some(self.remove_slot(slot?, hash))
    }

    /// [`Self::remove`] of a `str` key holding `text`, without building it.
    pub fn remove_str(&mut self, text: &str) -> Option<T> {
        let (slot, hash) = self.probe(|| hash_str(text), |candidate| key_is_str(candidate, text));
        Some(self.remove_slot(slot?, hash))
    }

    /// Removes the entry `index` entries from the start, as
    /// [`Self::remove`] does.
    pub fn remove_index(&mut self, index: usize) -> Option<T> {
        let slot = match self.eager() {
            EagerRef::Small(entries) => (index < entries.len()).then_some(index)?,
            EagerRef::Large(large) => large.slot_of(index)?,
        };
        Some(self.remove_slot(slot, None))
    }

    /// Removes the entry in `slot`. `hash` is its key's hash when a probe already has it.
    fn remove_slot(&mut self, slot: usize, hash: Option<u64>) -> T {
        let removed = match self.eager_mut() {
            EagerMut::Small(entries) => return EntriesArc::make_mut(entries).remove(slot),
            EagerMut::Large(large) => EntriesArc::make_mut(large).take_slot(slot, hash),
        };
        if self.len() <= INDEX_THRESHOLD {
            self.rebuild_index();
        }
        removed
    }

    pub fn clear(&mut self) {
        if let Storage::Words(words) = &mut self.storage {
            if let Some(map) = EntriesArc::get_mut(words) {
                map.clear();
            } else {
                *self = Self::default();
            }
            return;
        }
        // A tape's entries or a union are shared and never written: the
        // handle lets go of them without making them values first.
        if matches!(
            self.storage,
            Storage::Lazy(_) | Storage::Union(_) | Storage::TextWords(_)
        ) {
            *self = Self::default();
            return;
        }
        match self.eager_mut() {
            EagerMut::Small(entries) => match EntriesArc::get_mut(entries) {
                Some(entries) => {
                    entries.entries.clear();
                    entries.names.fill(0);
                }
                None => *entries = EntriesArc::new(Small::default()),
            },
            EagerMut::Large(large) => {
                // Clearing an unshared collection keeps its room.
                let entries = match EntriesArc::get_mut(large) {
                    Some(large) => {
                        clear_slots(&mut large.slots);
                        Vec::with_capacity(large.slots.capacity())
                    }
                    None => Vec::new(),
                };
                self.storage = Storage::Small(EntriesArc::new(Small::from_entries(entries)));
            }
        }
    }

    /// Removes and returns the last entry.
    pub fn pop(&mut self) -> Option<T> {
        let index = self.len().checked_sub(1)?;
        self.remove_index(index)
    }

    /// Picks the storage that fits the current length and rebuilds the
    /// index from the entries.
    fn rebuild_index(&mut self) {
        let entries = match self.eager_mut() {
            EagerMut::Small(entries) => std::mem::take(EntriesArc::make_mut(entries)).entries,
            EagerMut::Large(large) => std::mem::take(&mut EntriesArc::make_mut(large).slots)
                .into_iter()
                .flatten()
                .collect(),
        };
        if entries.len() <= INDEX_THRESHOLD {
            self.storage = Storage::Small(EntriesArc::new(Small::from_entries(entries)));
            return;
        }
        // Entries with far more room than they fill come from a cleared
        // large collection (see `clear`), which grows back to its old size
        // more often than not: the index takes that room at once instead
        // of doubling its way back.
        let room = if entries.capacity() / 4 > entries.len() {
            entries.capacity()
        } else {
            entries.len()
        };
        let mut index = HashTable::with_capacity(room);
        for (position, entry) in entries.iter().enumerate() {
            let hash = hash_value(entry.key());
            let duplicate = index
                .find(hash, |&(entry_hash, candidate): &(u64, usize)| {
                    entry_hash == hash && entries[candidate].key() == entry.key()
                })
                .is_some();
            if !duplicate {
                index.insert_unique(hash, (hash, position), |&(hash, _)| hash);
            }
        }
        self.storage = Storage::Large(EntriesArc::new(Large {
            slots: entries.into_iter().map(Some).collect(),
            index: KeyIndex::Hashed(index),
            holes: 0,
            cursor: LookupCursor::default(),
            hint_slots: None,
            place: PlaceHint::default(),
        }));
    }
}

impl DictEntries {
    /// The leaf lookup can only return an existing value in eager storage.
    /// It never initializes lazy entries or allocates.
    #[inline(always)]
    pub(crate) fn inline_value(&self, key: &Value) -> Option<&Value> {
        let Storage::Small(entries) = &self.storage else {
            return None;
        };
        let slot = entries.inline_slot(key)?;
        Some(&entries.entries.get(slot)?.1)
    }

    /// As above. Leave copying shared storage to the ordinary write path.
    #[inline(always)]
    pub(crate) fn inline_value_mut(&mut self, key: &Value) -> Option<&mut Value> {
        let Storage::Small(entries) = &mut self.storage else {
            return None;
        };
        let entries = EntriesArc::get_mut(entries)?;
        let slot = entries.inline_slot(key)?;
        Some(&mut entries.entries.get_mut(slot)?.1)
    }

    /// The entries of the object `node` in a tape, read from the tape until
    /// a read needs them as values.
    pub fn from_json_object(node: crate::json_tape::JsonNode) -> Self {
        fn build(node: &crate::json_tape::JsonNode) -> Eager<(Value, Value)> {
            // The parse took no object that repeats a key.
            DictEntries::from(node.object_entries()).into_eager()
        }
        Self {
            storage: Storage::Lazy(Arc::new(LazyEntries {
                source: node,
                build,
                realized: OnceLock::new(),
            })),
        }
    }

    /// The tape object these entries are still read from, before any read
    /// needed them as values.
    pub fn unrealized_json(&self) -> Option<&crate::json_tape::JsonNode> {
        match &self.storage {
            Storage::Lazy(lazy) if lazy.realized.get().is_none() => Some(&lazy.source),
            _ => None,
        }
    }

    pub fn value_of(&self, key: &Value) -> Option<&Value> {
        self.find(key).map(|(_, value)| value)
    }

    /// [`Self::value_of`] a `str` key holding `text`.
    pub fn value_of_str(&self, text: &str) -> Option<&Value> {
        self.position_str(text).map(|slot| &self.at_slot(slot).1)
    }

    /// [`Self::value_of`] an integer key equal to `integer`.
    #[inline(always)]
    pub fn value_of_i64(&self, integer: i64) -> Option<&Value> {
        if let Storage::Large(large) = &self.storage {
            return large.lookup_i64(integer).map(|(_, entry)| &entry.1);
        }
        self.position_i64(integer).map(|slot| &self.at_slot(slot).1)
    }

    /// [`Self::value_of_i64`] of indexed entries, or `None` for entries in
    /// any other form. The read calls nothing that can fail: the keys of
    /// the hash were chosen when the index was first built, and the probe
    /// reads each slot it names with a checked read.
    #[inline(always)]
    pub fn indexed_value_of_i64(&self, integer: i64) -> Option<Option<&Value>> {
        match &self.storage {
            Storage::Large(large) => Some(large.lookup_i64(integer).map(|(_, entry)| &entry.1)),
            _ => None,
        }
    }

    /// The value in `slot`, for writing.
    pub fn value_at_mut(&mut self, slot: usize) -> &mut Value {
        &mut self.at_slot_mut(slot).1
    }

    /// [`Self::insert`] under an `int64` key, which is hashed once and
    /// becomes a value only when the key is new.
    pub fn insert_i64(&mut self, key: i64, value: Value) -> Option<Value> {
        // A large dict, nearly every one an `int64` key reaches often,
        // hashes the key in place and probes and writes its table once.
        if let Storage::Large(large) = &mut self.storage {
            let large = EntriesArc::make_mut(large);
            if large.slots.len() == INDEX_THRESHOLD + 1 && large.holes == 0 {
                large.check_sequence(key);
            }
            if let KeyIndex::Consecutive { first, len, hashes } = &mut large.index {
                if let Some(slot) = key
                    .checked_sub(*first)
                    .and_then(|d| usize::try_from(d).ok())
                {
                    if let Some(Some(entry)) = large.slots.get_mut(slot) {
                        return Some(std::mem::replace(&mut entry.1, value));
                    }
                    // Reinserting an interior key must append at the end,
                    // so only the next physical slot can extend this run.
                    if slot == large.slots.len() && hashes.get().is_none() {
                        large
                            .slots
                            .push(Some((Value::Int(IntegerValue::from_i64(key)), value)));
                        *len += 1;
                        return None;
                    }
                }
            }
            let hash = hash_i64_after_miss(key);
            let found = large
                .index
                .table(&large.slots)
                .find(hash, |&(entry_hash, slot)| {
                    entry_hash == hash
                        && large.slots[slot]
                            .as_ref()
                            .is_some_and(|entry| key_is_i64(entry.key(), key))
                })
                .map(|&(_, slot)| slot);
            if let Some(entry) = found.and_then(|slot| large.slots[slot].as_mut()) {
                return Some(std::mem::replace(&mut entry.1, value));
            }
            let slot = large.slots.len();
            // The room is made before the entry is built, so the entry is
            // written where it goes instead of being built aside and
            // moved there.
            let table = large.index.table_mut(&large.slots);
            large.slots.reserve(1);
            large.slots.spare_capacity_mut()[0]
                .write(Some((Value::Int(IntegerValue::from_i64(key)), value)));
            // SAFETY: the slot after the last one was just written.
            unsafe { large.slots.set_len(slot + 1) };
            table.insert_unique(hash, (hash, slot), |&(hash, _)| hash);
            large.note_hint(key as u64, slot);
            return None;
        }
        match self.probe(
            || hash_i64_after_miss(key),
            |candidate| key_is_i64(candidate, key),
        ) {
            (Some(slot), _) => Some(std::mem::replace(self.value_at_mut(slot), value)),
            (None, hash) => {
                self.push_new_hashed((Value::Int(IntegerValue::from_i64(key)), value), hash);
                None
            }
        }
    }

    /// [`Self::insert`] under a `str` key holding `text`, which is hashed
    /// once and copied into a value only when the key is new.
    pub fn insert_str(&mut self, text: &str, value: Value) -> Option<Value> {
        match self.probe(|| hash_str(text), |candidate| key_is_str(candidate, text)) {
            (Some(slot), _) => Some(std::mem::replace(self.value_at_mut(slot), value)),
            (None, hash) => {
                self.push_new_hashed((Value::String(text.into()), value), hash);
                None
            }
        }
    }

    /// [`Self::insert`] of a key that is a tuple of the integers `words`,
    /// from 1 to 8 of them, which is hashed and compared before `make`
    /// makes the tuple for it.
    pub fn insert_words(
        &mut self,
        words: &[i64],
        make: impl FnOnce() -> Value,
        value: Value,
    ) -> Option<Value> {
        match self.probe(
            || hash_words(words.iter().copied()),
            |candidate| key_is_words(candidate, words),
        ) {
            (Some(slot), _) => Some(std::mem::replace(self.value_at_mut(slot), value)),
            (None, hash) => {
                self.push_new_hashed((make(), value), hash);
                None
            }
        }
    }

    /// [`Self::insert`] of a key that is a tuple of `elements`, which is
    /// hashed and compared before `make` makes the tuple for it.
    pub fn insert_scalar_tuple(
        &mut self,
        elements: &[Value],
        make: impl FnOnce() -> Value,
        value: Value,
    ) -> Option<Value> {
        match self.probe(
            || hash_scalar_tuple(elements),
            |candidate| key_is_tuple(candidate, elements),
        ) {
            (Some(slot), _) => Some(std::mem::replace(self.value_at_mut(slot), value)),
            (None, hash) => {
                self.push_new_hashed((make(), value), hash);
                None
            }
        }
    }

    /// Stores `value` under `key`. An equal key keeps its slot and its
    /// original key, and the replaced value is returned.
    pub fn insert(&mut self, key: Value, value: Value) -> Option<Value> {
        // A small dict scans and writes its one vector, made unshared once.
        if let EagerMut::Small(entries) = self.eager_mut() {
            let entries = EntriesArc::make_mut(entries);
            if let Some(entry) = entries
                .entries
                .iter_mut()
                .find(|(candidate, _)| key_equals(candidate, &key))
            {
                return Some(std::mem::replace(&mut entry.1, value));
            }
            if entries.len() < INDEX_THRESHOLD {
                entries.push((key, value));
                return None;
            }
        }
        match self.probe(|| hash_value(&key), |candidate| key_equals(candidate, &key)) {
            (Some(slot), _) => Some(std::mem::replace(self.value_at_mut(slot), value)),
            (None, hash) => {
                self.push_new_hashed((key, value), hash);
                None
            }
        }
    }
}

impl SetElements {
    /// Keeps the left-hand insertion order and appends previously absent right-hand
    /// entries. An indexed source already holds every key's hash.
    fn union(&self, other: &Self) -> Self {
        let (EagerRef::Large(left), EagerRef::Large(right)) = (self.eager(), other.eager()) else {
            let mut result = self.clone();
            for element in other.iter() {
                let (found, hash) =
                    result.probe(|| hash_value(element), |key| key_equals(key, element));
                if found.is_none() {
                    result.push_new_hashed(element.clone(), hash);
                }
            }
            return result;
        };
        if EntriesArc::ptr_eq(left, right) {
            return self.clone();
        }

        let mut added = Vec::new();
        let mut additional = 0;
        let mut right_end = 0;
        // These keys have value semantics even when two sets share their
        // backing. Resource and class payloads retain the eager copy/drop
        // behavior of the original union, including for discarded duplicates.
        let shareable = |element: &Value| {
            matches!(
                element,
                Value::Int(_)
                    | Value::Float(_)
                    | Value::Bool(_)
                    | Value::String(_)
                    | Value::Duration(_)
                    | Value::Unit
            )
        };
        let mut share_right = true;
        for &(hash, slot) in right.index.table(&right.slots) {
            let element = right.slots[slot].as_ref().expect("indexed set entry");
            share_right &= shareable(element);
            let found = left.find_hashed(hash, |_, candidate| key_equals(candidate, element));
            if found.is_none() {
                if added.is_empty() {
                    added.resize(right.slots.len().div_ceil(64), 0u64);
                }
                added[slot / 64] |= 1 << (slot % 64);
                additional += 1;
                right_end = right_end.max(slot + 1);
            }
        }
        if additional == 0 {
            return self.clone();
        }
        let snapshot = UnionEntries {
            left: EntriesArc::clone(left),
            right: EntriesArc::clone(right),
            added,
            len: self.len() + additional,
            right_end,
            materialize: |snapshot| EntriesArc::new(snapshot.copy_slots()),
            realized: OnceLock::new(),
        };
        let storage = if share_right && left.slots.iter().flatten().all(shareable) {
            Storage::Union(Arc::new(snapshot))
        } else {
            let mut stored = snapshot.copy_slots();
            if stored.holes != 0 {
                stored.pack();
            }
            Storage::Large(EntriesArc::new(stored))
        };
        Self { storage }
    }

    /// Adds `element` unless an equal one is present. Returns whether it was added.
    pub fn insert(&mut self, element: Value) -> bool {
        match self.probe(
            || hash_value(&element),
            |candidate| key_equals(candidate, &element),
        ) {
            (Some(_), _) => false,
            (None, hash) => {
                self.push_new_hashed(element, hash);
                true
            }
        }
    }

    /// [`Self::insert`] of a `str` holding `text`, which is hashed once
    /// and copied into a value only when it is new.
    pub fn insert_str(&mut self, text: &str) -> bool {
        match self.probe(|| hash_str(text), |candidate| key_is_str(candidate, text)) {
            (Some(_), _) => false,
            (None, hash) => {
                self.push_new_hashed(Value::String(text.into()), hash);
                true
            }
        }
    }

    /// [`Self::insert`] of `int64` `integer`, which is hashed and compared
    /// before a value is built for it.
    pub fn insert_i64(&mut self, integer: i64) -> bool {
        match self.probe(
            || hash_i64_after_miss(integer),
            |candidate| key_is_i64(candidate, integer),
        ) {
            (Some(_), _) => false,
            (None, hash) => {
                self.push_new_hashed(Value::Int(IntegerValue::from_i64(integer)), hash);
                true
            }
        }
    }
}

/// A `Vec` that clones share, for `list` elements. A clone shares the
/// storage. Mutable access through `DerefMut` copies shared storage first,
/// so every existing `Vec` write keeps value semantics.
///
/// The handle holds the `Vec` itself, so a list that is never copied makes
/// one allocation, its elements, and a read reaches them without a second
/// pointer. The first clone makes the count the handles then share. While
/// the count is above one, every handle holds the same pointer, capacity
/// and length and none changes them, so each reads the storage through its
/// own copy of the three words. The handle that brings the count to zero
/// drops the `Vec`.
///
/// A handle may instead read bytes it does not own, such as a mapped file
/// (see [`ExternalStorage`]). Its count then lives in the owner, which the
/// last handle releases instead of dropping the `Vec`, and the handle always
/// counts as shared, so every write copies the bytes first and nothing ever
/// grows, shrinks, or frees them.
pub struct SharedVec<T> {
    values: ManuallyDrop<Vec<T>>,
    /// The number of handles that share `values`, or null while this is
    /// the only one and no clone was ever made of it.
    holders: AtomicPtr<AtomicUsize>,
    /// The handles share the elements across threads as an `Arc` would.
    shared: PhantomData<Arc<Vec<T>>>,
}

impl<T> SharedVec<T> {
    pub const fn new() -> Self {
        Self::of(Vec::new())
    }

    const fn of(values: Vec<T>) -> Self {
        Self {
            values: ManuallyDrop::new(values),
            holders: AtomicPtr::new(std::ptr::null_mut()),
            shared: PhantomData,
        }
    }

    /// Whether this handle never had storage and shares none, so its drop
    /// frees nothing.
    #[inline(always)]
    pub fn holds_nothing(&self) -> bool {
        self.holders.load(Ordering::Relaxed).is_null() && self.values.capacity() == 0
    }

    /// Whether another handle shares this storage. Storage the handles do
    /// not own counts as shared even with one handle, so no write lands in
    /// it.
    #[inline]
    pub fn is_shared(&self) -> bool {
        let holders = self.holders.load(Ordering::Acquire);
        if is_external(holders) {
            return true;
        }
        // SAFETY: a count lives until its last handle drops.
        unsafe { holders.as_ref() }.is_some_and(|holders| holders.load(Ordering::Acquire) > 1)
    }

    /// Whether this handle reads storage that it does not own.
    #[inline]
    pub fn is_external(&self) -> bool {
        is_external(self.holders.load(Ordering::Relaxed))
    }

    /// The storage for writing when no other handle shares it, without a
    /// copy.
    #[inline]
    pub fn unshared_mut(&mut self) -> Option<&mut Vec<T>> {
        // A count of one cannot grow: only a clone of this handle could
        // raise it, and the caller holds the handle mutably.
        if self.is_shared() {
            None
        } else {
            Some(&mut self.values)
        }
    }

    /// Gives up this handle's share of the storage, and returns the `Vec`
    /// when the handle was the last one. The handle must not be used
    /// again, except to be given a new `Vec`.
    ///
    /// # Safety
    ///
    /// The caller forgets the handle or overwrites its fields without
    /// dropping them.
    unsafe fn release(&mut self) -> Option<Vec<T>> {
        let holders = *self.holders.get_mut();
        if is_external(holders) {
            // SAFETY: the owner lives until its last handle releases it.
            unsafe { release_external(holders) };
            return None;
        }
        // SAFETY: the count lives until its last handle drops.
        let last = match unsafe { holders.as_ref() } {
            None => true,
            Some(count) => count.fetch_sub(1, Ordering::AcqRel) == 1,
        };
        if !last {
            return None;
        }
        if !holders.is_null() {
            // SAFETY: the last handle frees the count a clone boxed.
            drop(unsafe { Box::from_raw(holders) });
        }
        // SAFETY: no other handle is left to read the storage, and the
        // caller never reads this one's copy again.
        Some(unsafe { ManuallyDrop::take(&mut self.values) })
    }
}

/// The owner of bytes that [`SharedVec`] handles read in place without
/// owning them, such as a mapped file. It starts with the handles' count;
/// the handle that brings the count to zero calls `release` with the
/// owner's address, which frees the owner and whatever keeps the bytes
/// alive. A type that embeds it must be `#[repr(C)]` with this first.
#[repr(C)]
pub struct ExternalStorage {
    holders: AtomicUsize,
    release: unsafe fn(*mut ExternalStorage),
}

impl ExternalStorage {
    /// An owner for one handle, which `release` frees.
    pub const fn new(release: unsafe fn(*mut ExternalStorage)) -> Self {
        Self {
            holders: AtomicUsize::new(1),
            release,
        }
    }
}

/// The low bit of a handle's count address marks an external owner. Both
/// kinds of count are word aligned, so the bit is free.
const EXTERNAL_TAG: usize = 1;

#[inline(always)]
fn is_external(holders: *mut AtomicUsize) -> bool {
    holders as usize & EXTERNAL_TAG != 0
}

#[inline(always)]
fn untagged(holders: *mut AtomicUsize) -> *mut AtomicUsize {
    (holders as usize & !EXTERNAL_TAG) as *mut AtomicUsize
}

/// Gives up one handle's share of an external owner, and releases the
/// owner when it was the last.
///
/// # Safety
///
/// `holders` is a tagged external owner that the caller's handle shares.
#[cold]
unsafe fn release_external(holders: *mut AtomicUsize) {
    let owner = untagged(holders).cast::<ExternalStorage>();
    // SAFETY: the caller's share keeps the owner alive until here.
    let last = unsafe { &(*owner).holders }.fetch_sub(1, Ordering::AcqRel) == 1;
    if last {
        // SAFETY: no handle is left to read the owner or its bytes.
        unsafe { ((*owner).release)(owner) };
    }
}

impl SharedVec<u8> {
    /// A handle that reads `len` bytes at `bytes` in place. The handles
    /// made from it share `owner`, and the last one releases it. No handle
    /// writes, grows, or frees the bytes: a write copies them first.
    ///
    /// # Safety
    ///
    /// `bytes` is non-null and valid for reads of `len` bytes, which nothing
    /// writes, until `owner` is released. `owner` is a fresh
    /// [`ExternalStorage::new`] (or a `#[repr(C)]` type that starts with
    /// one) whose single count this handle takes.
    pub unsafe fn external(bytes: *const u8, len: usize, owner: *mut ExternalStorage) -> Self {
        debug_assert!(!bytes.is_null());
        debug_assert_eq!(owner as usize & EXTERNAL_TAG, 0);
        Self {
            // SAFETY: the `Vec` is only read. Every path that would free or
            // grow it checks for the external owner first (`release`), or
            // copies shared storage first (`DerefMut`, `into_vec`), and the
            // handle always counts as shared.
            values: ManuallyDrop::new(unsafe { Vec::from_raw_parts(bytes.cast_mut(), len, len) }),
            holders: AtomicPtr::new((owner as usize | EXTERNAL_TAG) as *mut AtomicUsize),
            shared: PhantomData,
        }
    }
}

impl<T> SharedVec<T> {
    /// Gives up this handle, and returns the storage when the handle was
    /// the last one to share it, for a caller that drops elements in a way
    /// of its own.
    pub fn into_last(self) -> Option<Vec<T>> {
        let mut this = ManuallyDrop::new(self);
        // SAFETY: the handle is forgotten.
        unsafe { this.release() }
    }
}

impl<T> Drop for SharedVec<T> {
    #[inline]
    fn drop(&mut self) {
        if self.holders.get_mut().is_null() {
            // A handle that never had storage holds no element to drop
            // and nothing to free, as an empty list mostly is.
            if self.values.capacity() == 0 {
                return;
            }
            // SAFETY: a handle with no count is the only one, and is not
            // used after its drop.
            unsafe { ManuallyDrop::drop(&mut self.values) };
            return;
        }
        // SAFETY: the handle is not used after its drop.
        drop(unsafe { self.release() });
    }
}

impl<T> Default for SharedVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Clone for SharedVec<T> {
    /// Shares the storage. A later write copies it first.
    fn clone(&self) -> Self {
        let mut holders = self.holders.load(Ordering::Acquire);
        if holders.is_null() {
            // The first clone makes the count, for this handle and the
            // clone. Another thread may clone the same handle at once
            // under a shared lock, and then one of the two counts wins.
            let made = Box::into_raw(Box::new(AtomicUsize::new(2)));
            match self.holders.compare_exchange(
                std::ptr::null_mut(),
                made,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => holders = made,
                Err(installed) => {
                    // SAFETY: the count was never published.
                    drop(unsafe { Box::from_raw(made) });
                    holders = installed;
                    // SAFETY: this handle keeps the count alive.
                    unsafe { &*holders }.fetch_add(1, Ordering::AcqRel);
                }
            }
        } else {
            // SAFETY: this handle keeps the count alive. An external
            // owner's count is its first field.
            unsafe { &*untagged(holders) }.fetch_add(1, Ordering::AcqRel);
        }
        Self {
            // SAFETY: the clone reads the same storage through its own
            // copy of the pointer, capacity and length, which no handle
            // changes while the count is above one, and only the last
            // handle drops the `Vec`.
            values: unsafe { std::ptr::read(&self.values) },
            holders: AtomicPtr::new(holders),
            shared: PhantomData,
        }
    }
}

impl<T> Deref for SharedVec<T> {
    type Target = Vec<T>;

    #[inline]
    fn deref(&self) -> &Vec<T> {
        &self.values
    }
}

impl<T: Clone> DerefMut for SharedVec<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Vec<T> {
        if self.is_shared() {
            self.unshare();
        }
        &mut self.values
    }
}

impl<T: Clone> SharedVec<T> {
    /// Gives this handle a copy of the storage that other handles share.
    #[cold]
    fn unshare(&mut self) {
        let copy = Vec::clone(&self.values);
        // SAFETY: the fields are overwritten below without a drop. The
        // other handles may have dropped since the check, and then the
        // old `Vec` is this handle's to drop.
        drop(unsafe { self.release() });
        self.values = ManuallyDrop::new(copy);
        *self.holders.get_mut() = std::ptr::null_mut();
    }

    pub fn into_vec(self) -> Vec<T> {
        let mut this = ManuallyDrop::new(self);
        let copy = this.is_shared().then(|| Vec::clone(&this.values));
        // SAFETY: the handle is forgotten.
        match (unsafe { this.release() }, copy) {
            (Some(values), _) => values,
            (None, Some(copy)) => copy,
            // The other handles copied nothing: they still hold the
            // storage, which this handle read while it held its share.
            (None, None) => unreachable!("an unshared handle is the last one"),
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedVec<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("SharedVec")
            .field(&*self.values)
            .finish()
    }
}

impl<T> From<Vec<T>> for SharedVec<T> {
    fn from(elements: Vec<T>) -> Self {
        Self::of(elements)
    }
}

impl<T> FromIterator<T> for SharedVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(elements: I) -> Self {
        Self::from(elements.into_iter().collect::<Vec<_>>())
    }
}

impl<T: Clone> IntoIterator for SharedVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.values.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedVec<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

impl<T: PartialEq> PartialEq for SharedVec<T> {
    fn eq(&self, other: &Self) -> bool {
        // No pointer shortcut: a list holding NaN is not equal to itself.
        *self.values == *other.values
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for SharedVec<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        *self.values == *other
    }
}

/// The result of a set-algebra method, by name: a new set for `union`,
/// `intersection`, `difference`, and `symmetric_difference`, and whether the
/// relation holds for `is_subset`, `is_superset`, and `is_disjoint`. A new
/// set keeps the receiver's order, then `other`'s for the elements only
/// `other` has. `None` for any other name.
pub fn set_algebra(method: &str, left: &SetElements, right: &SetElements) -> Option<SetAlgebra> {
    let collect = |elements: &mut dyn Iterator<Item = &Value>| {
        let mut result = SetElements::new();
        for element in elements {
            result.insert(element.clone());
        }
        SetAlgebra::Elements(result)
    };
    let within = |inner: &SetElements, outer: &SetElements| {
        inner.len() <= outer.len() && inner.iter().all(|element| outer.contains_key(element))
    };
    Some(match method {
        "union" => SetAlgebra::Elements(left.union(right)),
        "intersection" => collect(&mut left.iter().filter(|element| right.contains_key(element))),
        "difference" => collect(&mut left.iter().filter(|element| !right.contains_key(element))),
        "symmetric_difference" => collect(
            &mut left
                .iter()
                .filter(|element| !right.contains_key(element))
                .chain(right.iter().filter(|element| !left.contains_key(element))),
        ),
        "is_subset" => SetAlgebra::Holds(within(left, right)),
        "is_superset" => SetAlgebra::Holds(within(right, left)),
        "is_disjoint" => {
            // Probe the larger set with the elements of the smaller.
            let (small, large) = if left.len() <= right.len() {
                (left, right)
            } else {
                (right, left)
            };
            SetAlgebra::Holds(!small.iter().any(|element| large.contains_key(element)))
        }
        _ => return None,
    })
}

/// What `set_algebra` computed.
pub enum SetAlgebra {
    Elements(SetElements),
    Holds(bool),
}

/// The set-algebra methods, in the order of their collection-operation
/// opcodes, which start at `SET_ALGEBRA_FIRST_OPCODE`.
pub const SET_ALGEBRA_METHODS: [&str; 7] = [
    "union",
    "intersection",
    "difference",
    "symmetric_difference",
    "is_subset",
    "is_superset",
    "is_disjoint",
];

pub const SET_ALGEBRA_FIRST_OPCODE: i64 = 8;

#[cfg(test)]
#[path = "collection_index_tests.rs"]
mod tests;
