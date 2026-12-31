//! The vocabulary file, and text to tokens and back.

use std::collections::HashMap;
use std::path::Path;

use crate::fault::{fault, Result};
use crate::hash::hash_hex;

const MOST_TOKENS: usize = 65_000;
const LONGEST_TOKEN: usize = 64;
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub struct Vocabulary {
    tokens: Vec<Vec<u8>>,
    /// A tree of the bytes of all tokens: the child of a node for a byte. The root is 0.
    children: HashMap<(u32, u8), u32>,
    /// The token that ends at each node.
    ends: Vec<Option<u16>>,
    pub hash: String,
}

impl Vocabulary {
    pub fn load(dir: &Path, file: &str) -> Result<Vocabulary> {
        let data = std::fs::read(dir.join(file)).map_err(|_| fault("io", file))?;
        Self::parse(&data).ok_or_else(|| fault("vocab", file))
    }

    fn parse(data: &[u8]) -> Option<Vocabulary> {
        let mut vocabulary = Vocabulary {
            tokens: Vec::new(),
            children: HashMap::new(),
            ends: vec![None],
            hash: hash_hex(data),
        };
        for line in data.strip_suffix(b"\n")?.split(|&byte| byte == b'\n') {
            let token = from_base64(line)?;
            let id = vocabulary.len();
            let single = id >= 256 || token[..] == [id as u8];
            if token.is_empty() || token.len() > LONGEST_TOKEN || id == MOST_TOKENS || !single {
                return None;
            }
            if !vocabulary.add(token) {
                return None;
            }
        }
        (vocabulary.len() >= 256).then_some(vocabulary)
    }

    /// Adds a token, if there is no equal one.
    fn add(&mut self, token: Vec<u8>) -> bool {
        let mut node = 0;
        for &byte in &token {
            let next = self.ends.len() as u32;
            node = *self.children.entry((node, byte)).or_insert(next);
            if node == next {
                self.ends.push(None);
            }
        }
        let end = &mut self.ends[node as usize];
        let is_new = end.is_none();
        if is_new {
            *end = Some(self.tokens.len() as u16);
            self.tokens.push(token);
        }
        is_new
    }

    /// The number of tokens without the two special ones.
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn padding(&self) -> u16 {
        self.tokens.len() as u16
    }

    pub fn end(&self) -> u16 {
        self.tokens.len() as u16 + 1
    }

    /// Adds the tokens of a text: at each place the longest one that fits.
    pub fn encode(&self, text: &str, out: &mut Vec<u16>) {
        let mut rest = text.as_bytes();
        while !rest.is_empty() {
            let (mut node, mut best, mut size) = (0, 0, 1);
            for (i, &byte) in rest.iter().enumerate() {
                let Some(&child) = self.children.get(&(node, byte)) else {
                    break;
                };
                node = child;
                if let Some(id) = self.ends[node as usize] {
                    (best, size) = (id, i + 1);
                }
            }
            out.push(best);
            rest = &rest[size..];
        }
    }

    pub fn decode(&self, ids: &[u64]) -> String {
        let tokens = ids
            .iter()
            .filter_map(|&id| self.tokens.get(usize::try_from(id).ok()?));
        let bytes: Vec<u8> = tokens.flatten().copied().collect();
        let mut text = String::new();
        for chunk in bytes.utf8_chunks() {
            text.push_str(chunk.valid());
            text.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
        }
        text
    }
}

pub fn to_base64(bytes: &[u8], out: &mut Vec<u8>) {
    for part in bytes.chunks(3) {
        let bits = part
            .iter()
            .enumerate()
            .fold(0, |bits, (i, &byte)| bits | u32::from(byte) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= part.len() {
                DIGITS[(bits >> (18 - 6 * i)) as usize & 63]
            } else {
                b'='
            });
        }
    }
}

/// The bytes of standard padded base64. The unused bits must be zero.
fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let digits = text
        .strip_suffix(b"==")
        .or(text.strip_suffix(b"="))
        .unwrap_or(text);
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for digit in digits {
        let value = DIGITS.iter().position(|known| known == digit)? as u32;
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0).then_some(out)
}
