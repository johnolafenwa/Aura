//! Cuts text into the pre-tokens that training and encoding work on.
//!
//! A first pass marks the places where the class of the bytes changes, in a
//! bit for each byte. The next cut is then found by counting zeros, without a
//! branch for each byte.

use multiversion::multiversion;

const LETTER: u8 = 1;
const NUMBER: u8 = 2;
const WHITE: u8 = 4;

/// The class of a byte, or 0 for all others. All bytes of a non-ASCII
/// character are letters, so cutting between classes never cuts a character.
#[inline(always)]
fn class(byte: u8) -> u8 {
    let letter = ((byte | 0x20).wrapping_sub(b'a') < 26) | (byte >= 0x80);
    let number = byte.wrapping_sub(b'0') < 10;
    let white = (byte == b' ') | (byte == b'\n');
    (u8::from(letter) * LETTER) | (u8::from(number) * NUMBER) | (u8::from(white) * WHITE)
}

/// The places where a run of one class starts, and the end of the text.
#[derive(Default)]
pub struct Starts {
    bits: Vec<u64>,
}

/// Packs 64 bytes, each 0 or 1, into bits.
#[inline(always)]
fn pack(flags: &[u8; 64]) -> u64 {
    let mut bits = 0;
    for (index, eight) in flags.chunks_exact(8).enumerate() {
        let eight = u64::from_le_bytes(eight.try_into().expect("chunks of eight"));
        bits |= (eight.wrapping_mul(0x0102_0408_1020_4080) >> 56) << (8 * index);
    }
    bits
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512vl", "x86_64+avx2"))]
fn mark(text: &[u8], bits: &mut Vec<u64>) {
    bits.clear();
    let mut last = 0;
    for block in text.chunks(64) {
        // The classes of the block, after that of the byte before it.
        let mut classes = [0u8; 65];
        classes[0] = last;
        for (class_of, &byte) in classes[1..].iter_mut().zip(block) {
            *class_of = class(byte);
        }
        last = classes[64];
        let mut flags = [0u8; 64];
        for (index, flag) in flags.iter_mut().enumerate() {
            *flag = u8::from(classes[index] != classes[index + 1]);
        }
        bits.push(pack(&flags));
    }
    if text.len().is_multiple_of(64) {
        bits.push(0);
    }
    bits[text.len() / 64] |= 1 << (text.len() % 64);
}

impl Starts {
    /// The first start at `from` or later. `from` is not past the text's end.
    #[inline(always)]
    fn next(&self, from: usize) -> usize {
        let mut word = from / 64;
        let mut bits = self.bits[word] >> (from % 64);
        if bits != 0 {
            return from + bits.trailing_zeros() as usize;
        }
        loop {
            word += 1;
            bits = self.bits[word];
            if bits != 0 {
                return 64 * word + bits.trailing_zeros() as usize;
            }
        }
    }
}

fn contraction(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [b'\'', b's' | b't' | b'm' | b'd', ..] => Some(2),
        [b'\'', b'r' | b'v', b'e', ..] | [b'\'', b'l', b'l', ..] => Some(3),
        _ => None,
    }
}

/// Calls `take` for each pre-token of `text`, with the text from there on and
/// the length of the pre-token. `starts` is room for this function.
#[inline(always)]
pub fn for_each_pretoken<'a>(
    text: &'a [u8],
    starts: &mut Starts,
    mut take: impl FnMut(&'a [u8], usize),
) {
    mark(text, &mut starts.bits);
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let mut end = starts.next(at + 1);
        match rest[0] {
            // The run after a space that stands alone or ends its own run
            // takes the space.
            b' ' if end == at + 1 && end < text.len() => end = starts.next(end + 1),
            b' ' | b'\n' if end < text.len() && end > at + 1 => end -= 1,
            b'\'' => end = contraction(rest).map_or(end, |length| at + length),
            _ => {}
        }
        take(rest, end - at);
        at = end;
    }
}
