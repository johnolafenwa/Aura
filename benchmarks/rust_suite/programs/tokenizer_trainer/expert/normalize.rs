//! Turns the text of a document into its clean form.

use multiversion::multiversion;

/// The number of code points of a text, of its letters, and of those that show.
#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub chars: u64,
    pub letters: u64,
    pub visible: u64,
}

/// Counts what the filters look at.
#[multiversion(targets("x86_64+avx512f+avx512bw+avx512vl", "x86_64+avx2"))]
pub fn count(text: &[u8]) -> Counts {
    let mut counts = Counts::default();
    // Few enough bytes that a count fits a byte.
    for block in text.chunks(128) {
        let (mut chars, mut letters, mut white) = (0u8, 0u8, 0u8);
        for &byte in block {
            let first = (byte as i8) >= -64;
            let letter = (byte | 0x20).wrapping_sub(b'a') < 26 || byte >= 0x80;
            chars += u8::from(first);
            letters += u8::from(first & letter);
            white += u8::from((byte == b' ') | (byte == b'\n'));
        }
        counts.chars += u64::from(chars);
        counts.letters += u64::from(letters);
        counts.visible += u64::from(chars - white);
    }
    counts
}

/// Whether the text surely is in its clean form. It says no to a few clean
/// texts whose characters start like ones that normalising changes.
#[multiversion(targets("x86_64+avx512f+avx512bw+avx512vl", "x86_64+avx2"))]
fn is_clean(text: &[u8]) -> bool {
    let is_white = |byte: &u8| *byte == b' ' || *byte == b'\n';
    if text.first().is_some_and(is_white) || text.last().is_some_and(is_white) {
        return false;
    }
    let mut dirty = false;
    for &byte in text {
        dirty |= (byte < 0x20) & (byte != b'\n');
        dirty |= byte == 0x7F;
        dirty |= (byte == 0xC2) | (byte == 0xE1) | (byte == 0xE2) | (byte == 0xE3) | (byte == 0xEF);
    }
    // White space does not end the text, so three in a row show in threes.
    let next = text.get(1..).unwrap_or_default();
    let third = text.get(2..).unwrap_or_default();
    for ((&a, &b), &c) in text.iter().zip(next).zip(third) {
        dirty |= (a == b' ') & ((b == b' ') | (b == b'\n'));
        dirty |= (a == b'\n') & ((b == b' ') | ((b == b'\n') & (c == b'\n')));
    }
    !dirty
}

/// Appends the clean form of `text`, which is UTF-8, to `out`.
pub fn normalize_into(text: &[u8], lowercase: bool, out: &mut Vec<u8>) {
    let start = out.len();
    if is_clean(text) {
        out.extend_from_slice(text);
    } else {
        normalize_slowly(text, out);
    }
    if lowercase {
        out[start..].make_ascii_lowercase();
    }
}

/// What a character of two or three bytes becomes: nothing, LF, a space, or
/// itself.
fn replace_wide(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [0xC2, 0x85] | [0xE2, 0x80, 0xA8 | 0xA9] => Some(b'\n'),
        [0xC2, 0xA0]
        | [0xE1, 0x9A, 0x80]
        | [0xE2, 0x80, 0x80..=0x8A | 0xAF]
        | [0xE2, 0x81, 0x9F]
        | [0xE3, 0x80, 0x80] => Some(b' '),
        [0xC2, 0x80..=0x9F | 0xAD]
        | [0xE2, 0x80, 0x8B]
        | [0xE2, 0x81, 0xA0]
        | [0xEF, 0xBB, 0xBF] => Some(0),
        _ => None,
    }
}

fn normalize_slowly(text: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    // Spaces and line feeds are held back until a visible character follows.
    let mut feeds = 0u32;
    let mut space = false;
    let mut rest = text;
    while let Some(&first) = rest.first() {
        let length = match first {
            0..=0x7F => 1,
            0x80..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        };
        let (character, tail) = rest.split_at(length);
        rest = tail;
        let change = match first {
            b'\r' if tail.first() == Some(&b'\n') => Some(0),
            b'\n' | b'\r' => Some(b'\n'),
            b' ' | b'\t' | 0x0B | 0x0C => Some(b' '),
            0..=0x1F | 0x7F => Some(0),
            0x20..=0x7E => None,
            _ => replace_wide(character),
        };
        match change {
            Some(b'\n') => {
                feeds += 1;
                space = false;
            }
            Some(b' ') => space = true,
            Some(_) => {}
            None => {
                if out.len() > start {
                    if feeds > 0 {
                        out.extend_from_slice(if feeds == 1 { b"\n" } else { b"\n\n" });
                    } else if space {
                        out.push(b' ');
                    }
                }
                feeds = 0;
                space = false;
                out.extend_from_slice(character);
            }
        }
    }
}
