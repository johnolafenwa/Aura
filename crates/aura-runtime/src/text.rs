//! The bytes of a `str` value, with a flag that records whether they are
//! all ASCII.
//!
//! Where every byte is ASCII, each Unicode scalar is one byte, so the
//! scalar length, indexing, and slicing need no decoding. The flag is set
//! when the text is built and kept through every change, so no operation
//! scans the text to find it again.
//!
//! A text of at most [`INLINE_CAPACITY`] bytes keeps them in the value
//! itself, so making, copying, and freeing a short string, such as a word,
//! a field, or a slice, allocates nothing. A longer text keeps a `String`.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;

/// The most bytes a text keeps in the value itself: what fits beside the
/// tag, the flag, and the length in the 32 bytes a `String` and its flag
/// take.
pub const INLINE_CAPACITY: usize = 29;

/// Copies `src` to `dst` as `copy_nonoverlapping` does, for an append to
/// a text. A copy of at most 32 bytes, as nearly every part is, moves its bytes as two
/// overlapping loads and stores of the widest size that fits, with no
/// call; a longer one calls the system copy.
///
/// # Safety
///
/// `dst` is valid for `src.len()` byte writes and does not overlap `src`.
#[inline(always)]
pub(crate) unsafe fn copy_bytes(src: &[u8], dst: *mut u8) {
    let len = src.len();
    let from = src.as_ptr();
    // SAFETY: each load reads bytes of `src`, and each store writes bytes
    // the caller gives, both inside the first `len`: the two halves
    // overlap when `len` is not twice the width. Both loads come before
    // the stores, and the ranges do not overlap, so the bytes are `src`'s.
    unsafe {
        macro_rules! halves {
            ($word:ty) => {{
                let width = std::mem::size_of::<$word>();
                let head = from.cast::<$word>().read_unaligned();
                let tail = from.add(len - width).cast::<$word>().read_unaligned();
                dst.cast::<$word>().write_unaligned(head);
                dst.add(len - width).cast::<$word>().write_unaligned(tail);
            }};
        }
        match len {
            0 => {}
            1 => dst.write(from.read()),
            2..=3 => halves!(u16),
            4..=7 => halves!(u32),
            8..=15 => halves!(u64),
            16..=32 => halves!(u128),
            _ => std::ptr::copy_nonoverlapping(from, dst, len),
        }
    }
}

/// The text of a `str` value. It compares, orders, and hashes as its
/// bytes do.
pub struct Text(Repr);

enum Repr {
    Inline {
        ascii: bool,
        len: u8,
        // If len < 8, the first word is zero-padded. Construction
        // zeroes unused bytes, appends only grow and clear resets it.
        bytes: [u8; INLINE_CAPACITY],
    },
    Heap {
        ascii: bool,
        text: String,
    },
}

impl Text {
    /// An empty text.
    pub const fn new() -> Self {
        Self(Repr::Inline {
            ascii: true,
            len: 0,
            bytes: [0; INLINE_CAPACITY],
        })
    }

    /// `text`, whose flag the caller already knows, in the value itself
    /// when it fits.
    pub(crate) fn from_str_with(text: &str, ascii: bool) -> Self {
        if text.len() <= INLINE_CAPACITY {
            let mut bytes = [0; INLINE_CAPACITY];
            copy_short(text.as_bytes(), &mut bytes);
            Self(Repr::Inline {
                ascii,
                len: text.len() as u8,
                bytes,
            })
        } else {
            Self(Repr::Heap {
                ascii,
                text: text.to_owned(),
            })
        }
    }

    /// [`From<&str>`] of a text longer than [`INLINE_CAPACITY`], which
    /// keeps its bytes on the heap.
    #[inline(never)]
    fn from_long(text: &str) -> Self {
        Self(Repr::Heap {
            ascii: text.is_ascii(),
            text: text.to_owned(),
        })
    }

    /// The text of the first `len` bytes of `bytes`, kept in the value
    /// itself, with its flag found as [`From<&str>`] finds it.
    ///
    /// # Safety
    ///
    /// `len` is at most [`INLINE_CAPACITY`], the first `len` bytes are
    /// UTF-8, and every byte after them is zero.
    #[inline(always)]
    pub(crate) unsafe fn from_inline_bytes(bytes: [u8; INLINE_CAPACITY], len: usize) -> Self {
        debug_assert!(len <= INLINE_CAPACITY);
        debug_assert!(bytes[len..].iter().all(|byte| *byte == 0));
        debug_assert!(std::str::from_utf8(&bytes[..len]).is_ok());
        Self(Repr::Inline {
            ascii: inline_bytes_are_ascii(&bytes),
            len: len as u8,
            bytes,
        })
    }

    /// The text `bytes` hold, or `None` when they are not UTF-8. A short
    /// text is checked in the copy the value keeps, as [`From<&str>`]
    /// finds its flag there, so ASCII bytes are read once. That path is
    /// inlined into each caller; a long text, and one with a byte that is
    /// not ASCII, takes [`Self::from_long_or_wide_utf8`].
    #[inline(always)]
    pub(crate) fn from_utf8(bytes: &[u8]) -> Option<Self> {
        if bytes.len() <= INLINE_CAPACITY {
            let mut copy = [0; INLINE_CAPACITY];
            copy_short(bytes, &mut copy);
            if inline_bytes_are_ascii(&copy) {
                return Some(Self(Repr::Inline {
                    ascii: true,
                    len: bytes.len() as u8,
                    bytes: copy,
                }));
            }
        }
        Self::from_long_or_wide_utf8(bytes)
    }

    /// [`Self::from_utf8`] for bytes that are not a short ASCII text.
    #[inline(never)]
    fn from_long_or_wide_utf8(bytes: &[u8]) -> Option<Self> {
        let ascii = bytes.is_ascii();
        let text = if ascii {
            // SAFETY: ASCII bytes are UTF-8.
            unsafe { std::str::from_utf8_unchecked(bytes) }
        } else {
            std::str::from_utf8(bytes).ok()?
        };
        Some(Self::from_str_with(text, ascii))
    }

    /// `text`, whose flag the caller already knows, kept in the `String`
    /// it came in.
    pub fn from_string_with(text: String, ascii: bool) -> Self {
        debug_assert_eq!(ascii, text.is_ascii());
        Self(Repr::Heap { ascii, text })
    }

    /// `left` followed by `right`, allocated once at its final size.
    pub fn concat(left: &Text, right: &Text) -> Text {
        let ascii = left.is_ascii() && right.is_ascii();
        let len = left.len() + right.len();
        if len <= INLINE_CAPACITY {
            let mut bytes = [0; INLINE_CAPACITY];
            bytes[..left.len()].copy_from_slice(left.as_bytes());
            bytes[left.len()..len].copy_from_slice(right.as_bytes());
            return Self(Repr::Inline {
                ascii,
                len: len as u8,
                bytes,
            });
        }
        let mut text = String::with_capacity(len);
        text.push_str(left);
        text.push_str(right);
        Self(Repr::Heap { ascii, text })
    }

    /// Copy and change case in one word. Only ASCII qualifies. Adding
    /// either bias to an ASCII byte cannot carry into the next byte.
    #[inline(always)]
    pub(crate) fn short_ascii_case(bytes: &[u8], upper: bool) -> Option<Self> {
        const HIGH: u64 = 0x8080_8080_8080_8080;
        const ONES: u64 = 0x0101_0101_0101_0101;
        let ShortBytes { word, len, .. } = ShortBytes::of(bytes)?;
        if word & HIGH != 0 {
            return None;
        }
        // Only the letters to change reach 128 with the first bias
        // but not with the second. Toggle their case bit.
        let first = if upper { b'a' } else { b'A' };
        let lo = ONES * u64::from(128 - first);
        let hi = ONES * u64::from(128 - (first + 26));
        let letters = ((word + lo) ^ (word + hi)) & HIGH;
        let mut bytes = [0; INLINE_CAPACITY];
        bytes[..8].copy_from_slice(&(word ^ (letters >> 2)).to_le_bytes());
        Some(Self(Repr::Inline {
            ascii: true,
            len,
            bytes,
        }))
    }

    /// Change only ASCII text in place. A Unicode case mapping can
    /// change the length and goes through the checked conversion.
    pub(crate) fn make_ascii_case(&mut self, upper: bool) -> bool {
        match &mut self.0 {
            Repr::Inline {
                ascii: true,
                len,
                bytes,
            } => {
                let bytes = &mut bytes[..usize::from(*len)];
                if upper {
                    bytes.make_ascii_uppercase()
                } else {
                    bytes.make_ascii_lowercase()
                }
            }
            Repr::Heap { ascii: true, text } => {
                if upper {
                    text.make_ascii_uppercase()
                } else {
                    text.make_ascii_lowercase()
                }
            }
            _ => return false,
        }
        true
    }

    /// The text with each ASCII letter mapped by `map`, such as
    /// `u8::to_ascii_lowercase`, or `None` when the text is not ASCII.
    pub fn map_ascii(&self, map: fn(&u8) -> u8) -> Option<Text> {
        if !self.is_ascii() {
            return None;
        }
        if self.len() <= INLINE_CAPACITY {
            let mut bytes = [0; INLINE_CAPACITY];
            for (out, byte) in bytes.iter_mut().zip(self.as_bytes()) {
                *out = map(byte);
            }
            return Some(Self(Repr::Inline {
                ascii: true,
                len: self.len() as u8,
                bytes,
            }));
        }
        let bytes = self.as_bytes().iter().map(map).collect::<Vec<_>>();
        // SAFETY: mapping ASCII bytes to ASCII bytes keeps them UTF-8.
        let text = unsafe { String::from_utf8_unchecked(bytes) };
        Some(Self(Repr::Heap { ascii: true, text }))
    }

    /// Whether every byte is ASCII.
    pub fn is_ascii(&self) -> bool {
        match &self.0 {
            Repr::Inline { ascii, .. } | Repr::Heap { ascii, .. } => *ascii,
        }
    }

    /// The number of Unicode scalars.
    pub fn char_len(&self) -> usize {
        if self.is_ascii() {
            self.len()
        } else {
            self.chars().count()
        }
    }

    pub fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Inline { len, bytes, .. } => {
                // SAFETY: the inline bytes are only ever filled from `str`s,
                // whole, so the first `len` are UTF-8.
                unsafe { std::str::from_utf8_unchecked(&bytes[..usize::from(*len)]) }
            }
            Repr::Heap { text, .. } => text,
        }
    }

    /// The bytes of a text of at most eight bytes as one word, for
    /// [`Text::has_short_bytes`].
    #[inline(always)]
    pub(crate) fn short_bytes(&self) -> Option<ShortBytes> {
        match &self.0 {
            Repr::Inline { len, bytes, .. } if *len <= 8 => {
                let mask = ShortBytes::mask(*len);
                Some(ShortBytes {
                    word: first_word(bytes),
                    mask,
                    len: *len,
                })
            }
            Repr::Inline { .. } => None,
            Repr::Heap { text, .. } => ShortBytes::of(text.as_bytes()),
        }
    }

    /// Whether this text's bytes are those `short` holds. An inline text
    /// compares its length and one masked word, so bytes a shorter text
    /// left past its end never count.
    #[inline(always)]
    pub(crate) fn has_short_bytes(&self, short: ShortBytes) -> bool {
        match &self.0 {
            Repr::Inline { len, bytes, .. } => {
                *len == short.len && first_word(bytes) & short.mask == short.word
            }
            Repr::Heap { text, .. } => ShortBytes::of(text.as_bytes()) == Some(short),
        }
    }

    /// [`Text::short_bytes`] of an inline text, or `None` for a text on
    /// the heap, so a caller that only compares inline words needs no loop
    /// over a heap text's bytes.
    #[inline(always)]
    pub(crate) fn inline_short_bytes(&self) -> Option<ShortBytes> {
        match &self.0 {
            Repr::Inline { len, bytes, .. } if *len <= 8 => {
                let mask = ShortBytes::mask(*len);
                Some(ShortBytes {
                    word: first_word(bytes),
                    mask,
                    len: *len,
                })
            }
            _ => None,
        }
    }

    /// [`Text::has_short_bytes`] of an inline text, or `None` for a text on
    /// the heap.
    #[inline(always)]
    pub(crate) fn inline_has_short_bytes(&self, short: ShortBytes) -> Option<bool> {
        match &self.0 {
            Repr::Inline { len, bytes, .. } => {
                Some(*len == short.len && first_word(bytes) & short.mask == short.word)
            }
            Repr::Heap { .. } => None,
        }
    }

    pub fn into_string(self) -> String {
        match self.0 {
            Repr::Heap { text, .. } => text,
            Repr::Inline { .. } => self.as_str().to_owned(),
        }
    }

    /// The bytes the text can hold before it allocates again.
    pub fn capacity(&self) -> usize {
        match &self.0 {
            Repr::Inline { .. } => INLINE_CAPACITY,
            Repr::Heap { text, .. } => text.capacity(),
        }
    }

    /// Moves an inline text, whose flag is `ascii`, to a `String` with room
    /// for `additional` more bytes.
    fn spill(
        &mut self,
        ascii: bool,
        additional: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        let mut text = String::new();
        text.try_reserve((self.len() + additional).max(2 * INLINE_CAPACITY))?;
        text.push_str(self.as_str());
        self.0 = Repr::Heap { ascii, text };
        Ok(())
    }

    /// Appends `other`, whose flag the caller knows, when it fits in the
    /// storage the text already has, and returns whether it did. A text
    /// without the room is left as it is.
    #[inline(always)]
    pub fn push_within_capacity(&mut self, other: &str, other_ascii: bool) -> bool {
        match &mut self.0 {
            Repr::Inline { ascii, len, bytes } => {
                let start = usize::from(*len);
                let end = start + other.len();
                if end > INLINE_CAPACITY {
                    return false;
                }
                // SAFETY: the bytes from `start` to `end` are the value's.
                unsafe { copy_bytes(other.as_bytes(), bytes.as_mut_ptr().add(start)) };
                *len = end as u8;
                *ascii &= other_ascii;
            }
            Repr::Heap { ascii, text } => {
                if text.capacity() - text.len() < other.len() {
                    return false;
                }
                // SAFETY: the storage has room for `other` past the length,
                // and the bytes written are UTF-8 that follows UTF-8.
                unsafe {
                    let bytes = text.as_mut_vec();
                    let len = bytes.len();
                    copy_bytes(other.as_bytes(), bytes.as_mut_ptr().add(len));
                    bytes.set_len(len + other.len());
                }
                *ascii &= other_ascii;
            }
        }
        true
    }

    /// Appends `other`, whose flag the caller knows.
    fn push_with(&mut self, other: &str, other_ascii: bool) {
        if !self.push_within_capacity(other, other_ascii) {
            self.reserve(other.len());
            self.push_within_capacity(other, other_ascii);
        }
    }

    /// Appends `other`, whose flag the caller already knows, growing the
    /// storage once, or the error for storage that could not grow. A
    /// `String` grows by doubling, so a loop of appends copies each byte a
    /// bounded number of times.
    pub fn try_push_with(
        &mut self,
        other: &str,
        other_ascii: bool,
    ) -> Result<(), std::collections::TryReserveError> {
        if !self.push_within_capacity(other, other_ascii) {
            self.try_reserve(other.len())?;
            self.push_within_capacity(other, other_ascii);
        }
        Ok(())
    }

    /// Appends `other`, keeping the flag.
    pub fn push_str(&mut self, other: &str) {
        self.push_with(other, other.is_ascii());
    }

    /// Appends text whose flag is already known.
    pub fn push_text(&mut self, other: &Text) {
        self.push_with(other.as_str(), other.is_ascii());
    }

    pub fn push(&mut self, ch: char) {
        let mut buffer = [0; 4];
        self.push_with(ch.encode_utf8(&mut buffer), ch.is_ascii());
    }

    /// The bytes from `range`, which must fall on scalar boundaries. A part
    /// of ASCII text is ASCII.
    pub fn slice(&self, range: std::ops::Range<usize>) -> Text {
        let part = &self.as_str()[range];
        Self::from_str_with(part, self.is_ascii() || part.is_ascii())
    }

    pub fn try_reserve(
        &mut self,
        additional: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        match &mut self.0 {
            Repr::Inline { len, .. } if usize::from(*len) + additional <= INLINE_CAPACITY => Ok(()),
            Repr::Inline { ascii, .. } => {
                let ascii = *ascii;
                self.spill(ascii, additional)
            }
            Repr::Heap { text, .. } => text.try_reserve(additional),
        }
    }

    pub fn reserve(&mut self, additional: usize) {
        let reserved = self.try_reserve(additional);
        reserved
            .unwrap_or_else(|_| std::alloc::handle_alloc_error(std::alloc::Layout::new::<u8>()));
    }

    /// Frees the storage of a text on the heap, as dropping the text
    /// does, inlined into its caller.
    ///
    /// # Safety
    ///
    /// The text is not used again, and is not dropped.
    #[inline(always)]
    pub(crate) unsafe fn free_in_place(&mut self) {
        if let Repr::Heap { text, .. } = &mut self.0 {
            if text.capacity() != 0 {
                // SAFETY: the caller's contract: the `String` is read out
                // once and dropped here.
                drop(unsafe { std::ptr::read(text) });
            }
        }
    }

    pub fn clear(&mut self) {
        match &mut self.0 {
            Repr::Inline { ascii, len, bytes } => {
                bytes[..8].fill(0);
                *len = 0;
                *ascii = true;
            }
            Repr::Heap { ascii, text } => {
                text.clear();
                *ascii = true;
            }
        }
    }
}

/// The bytes of a text of at most eight bytes, byte `i` in bits `8 * i`
/// up of `word` and the bits past `len` bytes zero; `mask` keeps the first
/// `len` bytes of a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShortBytes {
    word: u64,
    mask: u64,
    len: u8,
}

impl ShortBytes {
    /// Up to seven bytes and their length fit in one word. Reserve zero
    /// for unused slots, including in a table containing the empty key.
    #[inline(always)]
    pub(crate) fn packed(self) -> Option<u64> {
        (self.len < 8).then_some(self.word | ((u64::from(self.len) + 1) << 56))
    }

    /// A one-byte hint for a small dict scan. The lookup still compares
    /// every byte of the candidate. Different lengths can have the same
    /// word if the last bytes are zero.
    #[inline(always)]
    pub(crate) fn hint_byte(self) -> u8 {
        (self.word.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as u8 ^ self.len
    }

    /// A word for speculative slot selection. Varying suffixes contribute
    /// to the low bits. A hit still has to match the full key.
    #[inline(always)]
    pub(crate) fn hint_word(self) -> u64 {
        self.word.swap_bytes() ^ (u64::from(self.len) << 32)
    }

    #[inline(always)]
    pub(crate) fn of(bytes: &[u8]) -> Option<Self> {
        let len = u8::try_from(bytes.len()).ok().filter(|len| *len <= 8)?;
        // Overlap two reads for lengths between powers of two. The
        // common bytes have the same bits in each word.
        let n = bytes.len();
        let word = match len {
            0 => 0,
            1 => u64::from(bytes[0]),
            2..=3 => {
                u64::from(u16::from_le_bytes([bytes[0], bytes[1]]))
                    | (u64::from(bytes[n - 1]) << ((n - 1) * 8))
            }
            _ => {
                let first = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let last = u32::from_le_bytes(bytes[n - 4..].try_into().unwrap());
                u64::from(first) | (u64::from(last) << ((n - 4) * 8))
            }
        };
        Some(Self {
            word,
            mask: Self::mask(len),
            len,
        })
    }

    /// The mask of the first `len` bytes, `len` at most eight.
    #[inline(always)]
    fn mask(len: u8) -> u64 {
        const MASKS: [u64; 9] = {
            let mut masks = [u64::MAX; 9];
            let mut len = 0;
            while len < 8 {
                masks[len] = (1 << (8 * len)) - 1;
                len += 1;
            }
            masks
        };
        MASKS[usize::from(len)]
    }
}

/// The first eight inline bytes as a word, byte `i` in bits `8 * i` up.
#[inline(always)]
fn first_word(bytes: &[u8; INLINE_CAPACITY]) -> u64 {
    let (first, _) = bytes
        .split_first_chunk::<8>()
        .expect("an inline text keeps more than eight bytes");
    u64::from_le_bytes(*first)
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

/// A copy of a short text is kept inline, wherever the original lies.
impl Clone for Text {
    fn clone(&self) -> Self {
        match &self.0 {
            Repr::Inline { ascii, len, bytes } => Self(Repr::Inline {
                ascii: *ascii,
                len: *len,
                bytes: *bytes,
            }),
            Repr::Heap { ascii, text } => Self::from_str_with(text, *ascii),
        }
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(Repr::Heap {
            ascii: text.is_ascii(),
            text,
        })
    }
}

impl From<&str> for Text {
    /// A short text is copied where the caller keeps the value, so that
    /// path is inlined into each caller; a long text takes
    /// [`Text::from_long`].
    #[inline]
    fn from(text: &str) -> Self {
        if text.len() > INLINE_CAPACITY {
            return Self::from_long(text);
        }
        // A short text is copied into the value first and its flag found
        // there: the copy is a fixed number of bytes whose unused ones are
        // zero, so four overlapping words show whether any byte has its
        // top bit set, with no loop over a length.
        let mut bytes = [0; INLINE_CAPACITY];
        copy_short(text.as_bytes(), &mut bytes);
        Self(Repr::Inline {
            ascii: inline_bytes_are_ascii(&bytes),
            len: text.len() as u8,
            bytes,
        })
    }
}

/// Copies `bytes`, at most [`INLINE_CAPACITY`] of them, to the start of
/// `into`, as `into[..bytes.len()].copy_from_slice(bytes)` would, with two
/// overlapping copies of a fixed width (16, 8, 4 or 2 bytes, or the one
/// byte) instead of a call for a copy of any length: a short text is
/// copied in a few moves.
#[inline(always)]
fn copy_short(bytes: &[u8], into: &mut [u8; INLINE_CAPACITY]) {
    let len = bytes.len();
    assert!(len <= INLINE_CAPACITY);
    if len >= 16 {
        into[..16].copy_from_slice(&bytes[..16]);
        into[len - 16..len].copy_from_slice(&bytes[len - 16..]);
    } else if len >= 8 {
        into[..8].copy_from_slice(&bytes[..8]);
        into[len - 8..len].copy_from_slice(&bytes[len - 8..]);
    } else if len >= 4 {
        into[..4].copy_from_slice(&bytes[..4]);
        into[len - 4..len].copy_from_slice(&bytes[len - 4..]);
    } else if len >= 2 {
        into[..2].copy_from_slice(&bytes[..2]);
        into[len - 2..len].copy_from_slice(&bytes[len - 2..]);
    } else if let [byte] = bytes {
        into[0] = *byte;
    }
}

/// Whether no byte of an inline text's storage has its top bit set. The
/// bytes past the text's length are zero, so this is whether the text is
/// ASCII.
#[inline(always)]
fn inline_bytes_are_ascii(bytes: &[u8; INLINE_CAPACITY]) -> bool {
    const TOP_BITS: u64 = 0x8080_8080_8080_8080;
    let word = |start: usize| {
        let mut word = [0; 8];
        word.copy_from_slice(&bytes[start..start + 8]);
        u64::from_ne_bytes(word)
    };
    // The last word overlaps the third: the storage is not a whole number
    // of words.
    (word(0) | word(8) | word(16) | word(INLINE_CAPACITY - 8)) & TOP_BITS == 0
}

impl From<&String> for Text {
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}

impl From<char> for Text {
    fn from(ch: char) -> Self {
        let mut buffer = [0; 4];
        Self::from_str_with(ch.encode_utf8(&mut buffer), ch.is_ascii())
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.into_string()
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<[u8]> for Text {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsRef<std::path::Path> for Text {
    fn as_ref(&self) -> &std::path::Path {
        self.as_str().as_ref()
    }
}

impl AsRef<std::ffi::OsStr> for Text {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.as_str().as_ref()
    }
}

impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl Hash for Text {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl FromIterator<char> for Text {
    fn from_iter<I: IntoIterator<Item = char>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<String>())
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
