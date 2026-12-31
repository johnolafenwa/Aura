//! Byte-pair encoding: the file of tokens, text to tokens, and tokens to bytes.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

use hashbrown::HashMap;

use crate::fault::{Fault, Result};

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The tokens that text never makes, in the order of their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    Begin,
    End,
    System,
    User,
    Assistant,
}

pub const SPECIALS: usize = 5;

pub struct Tokenizer {
    tokens: Vec<Vec<u8>>,
    /// The token of each single byte.
    singles: Vec<u32>,
    /// The token that two neighbours become.
    joined: HashMap<u64, u32>,
}

/// Pieces longer than this are not kept, and are joined with a heap.
const SHORT: usize = 48;
/// The most kept pieces. Then all are forgotten.
const MOST_KEPT: usize = 1 << 15;

/// The tokens of pieces that were encoded before.
#[derive(Default)]
pub struct Kept {
    places: HashMap<Box<[u8]>, Range<u32>>,
    tokens: Vec<u32>,
}

fn pair(left: u32, right: u32) -> u64 {
    u64::from(left) << 32 | u64::from(right)
}

impl Tokenizer {
    pub fn from_file(data: &[u8]) -> Result<Self> {
        let body = data.strip_suffix(b"\n").ok_or(Fault::Tokenizer)?;
        let mut tokens = Vec::new();
        let mut ranks = HashMap::new();
        for (rank, line) in body.split(|&byte| byte == b'\n').enumerate() {
            let token = parse_line(line, rank).ok_or(Fault::Tokenizer)?;
            if ranks.insert(token.clone(), rank as u32).is_some() {
                return Err(Fault::Tokenizer);
            }
            tokens.push(token);
        }
        let rank = |bytes: &[u8]| ranks.get(bytes).copied();
        let singles = (0..=255u8)
            .map(|byte| rank(&[byte]))
            .collect::<Option<_>>()
            .ok_or(Fault::Tokenizer)?;
        // All ways to cut each token into two others.
        let mut joined = HashMap::new();
        for (token, bytes) in tokens.iter().enumerate() {
            for (left, right) in (1..bytes.len()).map(|cut| bytes.split_at(cut)) {
                if let (Some(left), Some(right)) = (rank(left), rank(right)) {
                    joined.insert(pair(left, right), token as u32);
                }
            }
        }
        Ok(Self {
            tokens,
            singles,
            joined,
        })
    }

    /// The number of tokens with the special ones.
    pub fn vocab(&self) -> usize {
        self.tokens.len() + SPECIALS
    }

    pub fn special(&self, special: Special) -> u32 {
        self.tokens.len() as u32 + special as u32
    }

    /// The bytes of a token. A special one has none.
    pub fn bytes(&self, token: u32) -> &[u8] {
        self.tokens.get(token as usize).map_or(&[], Vec::as_slice)
    }

    /// Adds the tokens of a text to `out`.
    pub fn encode(&self, text: &str, kept: &mut Kept, out: &mut Vec<u32>) {
        for piece in pieces(text) {
            let piece = piece.as_bytes();
            if piece.len() > SHORT {
                self.encode_long(piece, out);
            } else if let Some(place) = kept.places.get(piece) {
                out.extend_from_slice(&kept.tokens[place.start as usize..place.end as usize]);
            } else {
                if kept.places.len() >= MOST_KEPT {
                    *kept = Kept::default();
                }
                let start = kept.tokens.len();
                self.encode_short(piece, &mut kept.tokens);
                out.extend_from_slice(&kept.tokens[start..]);
                kept.places
                    .insert(piece.into(), start as u32..kept.tokens.len() as u32);
            }
        }
    }

    fn join(&self, left: u32, right: u32) -> Option<u32> {
        self.joined.get(&pair(left, right)).copied()
    }

    /// Joins the best pair of neighbours until no pair is a token.
    fn encode_short(&self, piece: &[u8], out: &mut Vec<u32>) {
        let start = out.len();
        out.extend(piece.iter().map(|&byte| self.singles[usize::from(byte)]));
        loop {
            let pairs = out[start..].windows(2).enumerate();
            let best = pairs
                .filter_map(|(at, pair)| Some((self.join(pair[0], pair[1])?, at)))
                .min();
            let Some((token, at)) = best else { return };
            out[start + at] = token;
            out.remove(start + at + 1);
        }
    }

    /// The same for a piece of any length, in time that hardly grows more than it.
    fn encode_long(&self, piece: &[u8], out: &mut Vec<u32>) {
        const GONE: u32 = u32::MAX;
        let mut symbols: Vec<u32> = piece
            .iter()
            .map(|&byte| self.singles[usize::from(byte)])
            .collect();
        let size = symbols.len();
        let mut after: Vec<u32> = (1..=size as u32).collect();
        let mut before: Vec<u32> = (0..size as u32).map(|at| at.wrapping_sub(1)).collect();
        // The joined token, its place, and the right part to see if it is still there.
        let mut heap = BinaryHeap::new();
        for at in 0..size - 1 {
            if let Some(token) = self.join(symbols[at], symbols[at + 1]) {
                heap.push(Reverse((token, at as u32, symbols[at], symbols[at + 1])));
            }
        }
        while let Some(Reverse((token, at, left, right))) = heap.pop() {
            let next = after[at as usize] as usize;
            if symbols[at as usize] != left || next >= size || symbols[next] != right {
                continue;
            }
            symbols[at as usize] = token;
            symbols[next] = GONE;
            let next = after[next];
            after[at as usize] = next;
            if let Some(&symbol) = symbols.get(next as usize) {
                before[next as usize] = at;
                if let Some(joined) = self.join(token, symbol) {
                    heap.push(Reverse((joined, at, token, symbol)));
                }
            }
            let previous = before[at as usize];
            if let Some(&symbol) = symbols.get(previous as usize) {
                if let Some(joined) = self.join(symbol, token) {
                    heap.push(Reverse((joined, previous, symbol, token)));
                }
            }
        }
        out.extend(symbols.into_iter().filter(|&symbol| symbol != GONE));
    }

    pub fn decode(&self, tokens: &[u32]) -> String {
        let bytes: Vec<u8> = tokens
            .iter()
            .flat_map(|&token| self.bytes(token))
            .copied()
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// One line of the file for each token.
pub fn to_file(tokens: &[Vec<u8>]) -> Vec<u8> {
    let mut out = String::new();
    for (rank, token) in tokens.iter().enumerate() {
        push_base64(&mut out, token);
        out.push_str(&format!(" {rank}\n"));
    }
    out.into_bytes()
}

fn parse_line(line: &[u8], rank: usize) -> Option<Vec<u8>> {
    let space = line.iter().position(|&byte| byte == b' ')?;
    if line[space + 1..] != *rank.to_string().as_bytes() {
        return None;
    }
    from_base64(&line[..space]).filter(|token| !token.is_empty())
}

fn push_base64(out: &mut String, bytes: &[u8]) {
    for group in bytes.chunks(3) {
        let mut bits = [0; 3];
        bits[..group.len()].copy_from_slice(group);
        let bits = u32::from_be_bytes([0, bits[0], bits[1], bits[2]]);
        for place in 0..4 {
            out.push(if place <= group.len() {
                char::from(BASE64[(bits >> (18 - 6 * place)) as usize & 63])
            } else {
                '='
            });
        }
    }
}

fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let digits = text
        .strip_suffix(b"==")
        .or(text.strip_suffix(b"="))
        .unwrap_or(text);
    let mut out = Vec::with_capacity(digits.len());
    for group in digits.chunks(4) {
        let mut bits = 0u32;
        for &digit in group {
            bits = bits << 6 | BASE64.iter().position(|&known| known == digit)? as u32;
        }
        bits <<= 6 * (4 - group.len());
        let [_, bytes @ ..] = bits.to_be_bytes();
        let (kept, rest) = bytes.split_at(group.len() - 1);
        // The bits that padding leaves over are zero in the standard form.
        if rest.iter().any(|&byte| byte != 0) {
            return None;
        }
        out.extend_from_slice(kept);
    }
    Some(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Letter,
    Digit,
    Space,
    Newline,
    Other,
}

fn class(byte: u8) -> Class {
    match byte {
        b'A'..=b'Z' | b'a'..=b'z' | 0x80.. => Class::Letter,
        b'0'..=b'9' => Class::Digit,
        b' ' => Class::Space,
        b'\n' => Class::Newline,
        _ => Class::Other,
    }
}

/// Cuts text into the pieces that are encoded alone.
pub fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (piece, after) = rest.split_at(piece_length(rest.as_bytes()));
        rest = after;
        Some(piece)
    })
}

fn piece_length(bytes: &[u8]) -> usize {
    let start = usize::from(bytes[0] == b' ');
    let Some(kind) = bytes.get(start).map(|&byte| class(byte)) else {
        return 1;
    };
    let limit = match kind {
        Class::Space => return 1,
        Class::Newline if start == 1 => return 1,
        Class::Digit => 3,
        _ => usize::MAX,
    };
    let run = bytes[start..]
        .iter()
        .take(limit)
        .take_while(|&&byte| class(byte) == kind);
    start + run.count()
}
