//! Splits a statement into tokens that borrow from it.

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;

use crate::error::{Error, Result};

/// The kind of a token. Each keyword and each symbol is a kind of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
#[repr(u8)]
#[rustfmt::skip]
pub enum Kind {
    End, Name, Integer, Decimal, Text,
    LeftParen, RightParen, Comma, Dot, Semicolon, Star, Plus, Minus, Slash, Percent,
    Equal, NotEqual, Less, LessEqual, Greater, GreaterEqual, Concat,
    And, As, Asc, Begin, Between, By, Case, Cast, Check, Checkpoint, Commit, Create, Default,
    Delete, Desc, Distinct, Drop, Else, Exists, EndCase, Explain, From, Group, Having, In, Index,
    Insert, Into, Is, Join, Key, Left, Like, Limit, Not, Null, Offset, On, Or, Order, Primary,
    Rollback, Select, Set, Table, Then, Union, Unique, Update, Values, When, Where,
}

impl Kind {
    pub const COUNT: usize = Kind::Where as usize + 1;
}

#[rustfmt::skip]
const KEYWORDS: [(&[u8], Kind); 52] = [
    (b"and", Kind::And), (b"as", Kind::As), (b"asc", Kind::Asc), (b"begin", Kind::Begin),
    (b"between", Kind::Between), (b"by", Kind::By), (b"case", Kind::Case), (b"cast", Kind::Cast),
    (b"check", Kind::Check), (b"checkpoint", Kind::Checkpoint), (b"commit", Kind::Commit),
    (b"create", Kind::Create), (b"default", Kind::Default), (b"delete", Kind::Delete),
    (b"desc", Kind::Desc), (b"distinct", Kind::Distinct), (b"drop", Kind::Drop),
    (b"else", Kind::Else), (b"end", Kind::EndCase), (b"exists", Kind::Exists),
    (b"explain", Kind::Explain), (b"from", Kind::From), (b"group", Kind::Group),
    (b"having", Kind::Having), (b"in", Kind::In), (b"index", Kind::Index),
    (b"insert", Kind::Insert), (b"into", Kind::Into), (b"is", Kind::Is), (b"join", Kind::Join),
    (b"key", Kind::Key), (b"left", Kind::Left), (b"like", Kind::Like), (b"limit", Kind::Limit),
    (b"not", Kind::Not), (b"null", Kind::Null), (b"offset", Kind::Offset), (b"on", Kind::On),
    (b"or", Kind::Or), (b"order", Kind::Order), (b"primary", Kind::Primary),
    (b"rollback", Kind::Rollback), (b"select", Kind::Select), (b"set", Kind::Set),
    (b"table", Kind::Table), (b"then", Kind::Then), (b"union", Kind::Union),
    (b"unique", Kind::Unique), (b"update", Kind::Update), (b"values", Kind::Values),
    (b"when", Kind::When), (b"where", Kind::Where),
];

/// A keyword as its first eight bytes and its length.
#[derive(Clone, Copy)]
struct Slot {
    word: u64,
    length: u8,
    kind: Kind,
}

/// This multiplier gives every keyword its own slot.
const MULTIPLIER: u64 = 0x955c_63e0_7883_641f;

const fn slot_of(word: u64) -> usize {
    (word.wrapping_mul(MULTIPLIER) >> 57) as usize
}

static SLOTS: [Slot; 128] = {
    let mut slots = [Slot {
        word: 0,
        length: 0,
        kind: Kind::Name,
    }; 128];
    let mut k = 0;
    while k < KEYWORDS.len() {
        let (text, kind) = KEYWORDS[k];
        let mut word = 0;
        let mut i = 0;
        while i < text.len() && i < 8 {
            word |= (text[i] as u64) << (8 * i);
            i += 1;
        }
        let slot = slot_of(word);
        assert!(slots[slot].length == 0, "two keywords share a slot");
        slots[slot] = Slot {
            word,
            length: text.len() as u8,
            kind,
        };
        k += 1;
    }
    slots
};

const LETTER: u8 = 1;
const UPPER: u8 = 2;
const DIGIT: u8 = 4;
const SPACE: u8 = 8;

static CLASSES: [u8; 256] = {
    let mut classes = [0; 256];
    let mut byte = 0;
    while byte < 256 {
        classes[byte] = match byte as u8 {
            b'a'..=b'z' | b'_' => LETTER,
            b'A'..=b'Z' => LETTER | UPPER,
            b'0'..=b'9' => DIGIT,
            b' ' | b'\t' | b'\r' | b'\n' => SPACE,
            _ => 0,
        };
        byte += 1;
    }
    classes
};

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub kind: Kind,
    /// The byte offset of the token in the statement.
    pub start: u32,
    /// The value of a number.
    pub number: i64,
    /// A name in lower case, or the contents of a text literal.
    pub text: &'a [u8],
}

/// How many bytes after a statement may be read.
const PADDING: usize = 16;

/// A word in a statement.
struct Word {
    length: usize,
    /// The first eight bytes with bit 5 set, which makes letters lower case
    /// and tells `_` from them.
    folded: u64,
    has_upper: bool,
}

/// Reads the word at `start`.
///
/// # Safety
///
/// `start` must be followed by `PADDING` readable bytes after the end of the
/// text, the first of which is not part of a word.
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn read_word(start: *const u8) -> Word {
    use std::arch::x86_64::*;
    let (mut length, mut folded, mut uppers) = (0, 0, 0);
    loop {
        // SAFETY: the bytes before this chunk are in the word, so that the
        // chunk starts inside the text or right after it.
        let (in_word, upper, lower) = unsafe {
            let chunk = _mm_loadu_si128(start.add(length).cast());
            // Whether each byte is in a range, by a signed comparison.
            let within = |bytes, first: u8, last: u8| {
                let moved = _mm_add_epi8(bytes, _mm_set1_epi8((0x80 - first) as i8));
                _mm_cmplt_epi8(moved, _mm_set1_epi8((0x80 + (last - first) + 1) as i8))
            };
            let lower = _mm_or_si128(chunk, _mm_set1_epi8(0x20));
            let letters = within(lower, b'a', b'z');
            let others = _mm_or_si128(
                within(chunk, b'0', b'9'),
                _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'_' as i8)),
            );
            let in_word = _mm_movemask_epi8(_mm_or_si128(letters, others)) as u32;
            let upper = _mm_movemask_epi8(within(chunk, b'A', b'Z')) as u32;
            (in_word, upper, _mm_cvtsi128_si64(lower) as u64)
        };
        let count = (!in_word).trailing_zeros() as usize;
        uppers |= upper & ((1 << count) - 1);
        if length == 0 {
            folded = if count < 8 {
                lower & ((1 << (8 * count)) - 1)
            } else {
                lower
            };
        }
        length += count;
        if count < 16 {
            return Word {
                length,
                folded,
                has_upper: uppers != 0,
            };
        }
    }
}

/// Reads the word at `start`.
///
/// # Safety
///
/// As above.
#[cfg(not(target_arch = "x86_64"))]
#[inline]
unsafe fn read_word(start: *const u8) -> Word {
    let (mut length, mut folded, mut classes) = (0, 0, 0);
    loop {
        // SAFETY: the bytes before this one are in the word.
        let byte = unsafe { *start.add(length) };
        let class = CLASSES[byte as usize];
        if class & (LETTER | DIGIT) == 0 {
            return Word {
                length,
                folded,
                has_upper: classes & UPPER != 0,
            };
        }
        if length < 8 {
            folded |= ((byte | 0x20) as u64) << (8 * length);
        }
        classes |= class;
        length += 1;
    }
}

/// The tokens of `source`, closed by an `End` token.
pub fn tokenize<'a>(source: &'a [u8], arena: &'a Bump) -> Result<&'a [Token<'a>]> {
    // A copy with zeros after it needs no checks for its end: a zero is in no
    // word, number or run of spaces.
    let length = source.len();
    let padded = arena.alloc_slice_fill_copy(length + PADDING, 0);
    padded[..length].copy_from_slice(source);
    let padded = &*padded;
    let source = &padded[..length];
    let byte_at = |at: usize| {
        debug_assert!(at < padded.len());
        // SAFETY: `at` is at most one past a byte that is not a zero of the
        // padding.
        unsafe { *padded.get_unchecked(at) }
    };
    let class = |at: usize| CLASSES[byte_at(at) as usize];

    let mut tokens = BumpVec::with_capacity_in(length / 3 + 8, arena);
    let mut at = 0;
    loop {
        while class(at) == SPACE {
            at += 1;
        }
        let start = at;
        let byte = byte_at(at);
        let first_class = CLASSES[byte as usize];
        let mut token = Token {
            kind: Kind::End,
            start: start as u32,
            number: 0,
            text: &[],
        };
        if first_class & LETTER != 0 {
            // SAFETY: the text has `PADDING` zeros after it.
            let word = unsafe { read_word(padded.as_ptr().add(at)) };
            at += word.length;
            let text = &source[start..at];
            let slot = &SLOTS[slot_of(word.folded)];
            if slot.word == word.folded
                && slot.length as usize == text.len()
                && (text.len() <= 8 || text[8..].eq_ignore_ascii_case(b"nt"))
            {
                token.kind = slot.kind;
            } else {
                token.kind = Kind::Name;
                token.text = text;
                if word.has_upper {
                    let copy = arena.alloc_slice_copy(text);
                    copy.make_ascii_lowercase();
                    token.text = copy;
                }
            }
        } else if first_class == DIGIT {
            while class(at) == DIGIT {
                at += 1;
            }
            let mut whole = parse_digits(&source[start..at]);
            token.kind = Kind::Integer;
            if byte_at(at) == b'.' && class(at + 1) == DIGIT {
                let mut hundredths = 10 * (byte_at(at + 1) - b'0') as i64;
                at += 2;
                if class(at) == DIGIT {
                    hundredths += (byte_at(at) - b'0') as i64;
                    at += 1;
                    if class(at) == DIGIT {
                        return Err(Error::Syntax);
                    }
                }
                token.kind = Kind::Decimal;
                whole = whole.and_then(|w| w.checked_mul(100)?.checked_add(hundredths));
            }
            token.number = whole.ok_or(Error::Overflow)?;
        } else if byte == b'\'' {
            token.kind = Kind::Text;
            let end = |from: usize| {
                source[from..]
                    .iter()
                    .position(|&b| b == b'\'')
                    .map(|n| from + n)
            };
            at = end(start + 1).ok_or(Error::Syntax)? + 1;
            token.text = &source[start + 1..at - 1];
            if byte_at(at) == b'\'' {
                let mut text = BumpVec::new_in(arena);
                text.extend_from_slice_copy(token.text);
                while byte_at(at) == b'\'' {
                    let quote = at;
                    at = end(quote + 1).ok_or(Error::Syntax)? + 1;
                    text.extend_from_slice_copy(&source[quote..at - 1]);
                }
                token.text = text.into_bump_slice();
            }
        } else {
            let (kind, length) = match (byte, byte_at(at + 1)) {
                (0, _) if at == length => {
                    tokens.push(token);
                    return Ok(tokens.into_bump_slice());
                }
                (b'-', b'-') => {
                    let line = &source[at..];
                    at += line.iter().position(|&b| b == b'\n').unwrap_or(line.len());
                    continue;
                }
                (b'!', b'=') | (b'<', b'>') => (Kind::NotEqual, 2),
                (b'<', b'=') => (Kind::LessEqual, 2),
                (b'>', b'=') => (Kind::GreaterEqual, 2),
                (b'|', b'|') => (Kind::Concat, 2),
                (b'(', _) => (Kind::LeftParen, 1),
                (b')', _) => (Kind::RightParen, 1),
                (b',', _) => (Kind::Comma, 1),
                (b'.', _) => (Kind::Dot, 1),
                (b';', _) => (Kind::Semicolon, 1),
                (b'*', _) => (Kind::Star, 1),
                (b'+', _) => (Kind::Plus, 1),
                (b'-', _) => (Kind::Minus, 1),
                (b'/', _) => (Kind::Slash, 1),
                (b'%', _) => (Kind::Percent, 1),
                (b'=', _) => (Kind::Equal, 1),
                (b'<', _) => (Kind::Less, 1),
                (b'>', _) => (Kind::Greater, 1),
                _ => return Err(Error::Syntax),
            };
            token.kind = kind;
            at += length;
        }
        tokens.push(token);
    }
}

/// The value of a run of digits, unless it is out of range.
#[inline]
fn parse_digits(digits: &[u8]) -> Option<i64> {
    if digits.len() <= 18 {
        // Too short to overflow.
        return Some(
            digits
                .iter()
                .fold(0, |n, digit| n * 10 + (digit - b'0') as i64),
        );
    }
    digits.iter().try_fold(0i64, |n, digit| {
        n.checked_mul(10)?.checked_add((digit - b'0') as i64)
    })
}
