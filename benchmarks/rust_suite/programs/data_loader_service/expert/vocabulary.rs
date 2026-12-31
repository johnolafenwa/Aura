//! The vocabulary file, and text to tokens and back.
//!
//! The tokens are in a double-array tree: the child of a node for a byte is at
//! `base ^ byte`, if the node there is marked with this byte. No two nodes have
//! the same base, so the byte is enough to know whose child it is.

use std::path::Path;

use crate::fault::{fault, Result};
use crate::hash::hash_hex;

const MOST_TOKENS: usize = 65_000;
const LONGEST_TOKEN: usize = 64;
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const BLOCK: usize = 256;
/// How many of the last blocks are searched for room before a new one is added.
const OPEN_BLOCKS: usize = 16;

/// A node of the tree in one word: its base in the low 32 bits, the token that
/// ends at it in the next 16, then its byte, and two flags.
#[derive(Clone, Copy)]
struct Node(u64);

const USED: u64 = 1 << 56;
const TOKEN: u64 = 1 << 57;
const FREE: Node = Node(0);

impl Node {
    fn base(self) -> u32 {
        self.0 as u32
    }

    fn token(self) -> u16 {
        (self.0 >> 32) as u16
    }

    fn has_token(self) -> bool {
        self.0 & TOKEN != 0
    }

    fn is_child(self, byte: u8) -> bool {
        self.0 >> 48 & 0x1ff == 0x100 | u64::from(byte)
    }
}

pub struct Vocabulary {
    tokens: Vec<Vec<u8>>,
    /// Always whole blocks. The first one stays empty, for nodes without children,
    /// and the second one has the children of the root, which are all bytes.
    nodes: Vec<Node>,
    pub hash: String,
}

impl Vocabulary {
    pub fn load(dir: &Path, file: &str) -> Result<Vocabulary> {
        let data = std::fs::read(dir.join(file)).map_err(|_| fault("io", file))?;
        Self::parse(&data).ok_or_else(|| fault("vocab", file))
    }

    fn parse(data: &[u8]) -> Option<Vocabulary> {
        let mut tokens = Vec::new();
        for line in data.strip_suffix(b"\n")?.split(|&byte| byte == b'\n') {
            let token = from_base64(line)?;
            let id = tokens.len();
            let single = id >= 256 || token[..] == [id as u8];
            if token.is_empty() || token.len() > LONGEST_TOKEN || id == MOST_TOKENS || !single {
                return None;
            }
            tokens.push(token);
        }
        if tokens.len() < 256 {
            return None;
        }
        let nodes = tree(&tokens)?;
        Some(Vocabulary {
            tokens,
            nodes,
            hash: hash_hex(data),
        })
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
        let text = text.as_bytes();
        let nodes = &self.nodes[..];
        out.reserve(text.len());
        let mut at = 0;
        while let Some(&first) = text.get(at) {
            let mut node = nodes[BLOCK + usize::from(first)];
            let mut best = node.token();
            at += 1;
            let mut more = 0;
            for (i, &byte) in text[at..].iter().enumerate() {
                node = nodes[(node.base() ^ u32::from(byte)) as usize];
                if !node.is_child(byte) {
                    break;
                }
                if node.has_token() {
                    best = node.token();
                    more = i + 1;
                }
            }
            out.push(best);
            at += more;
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

/// The tree of the tokens, or nothing if two are equal.
fn tree(tokens: &[Vec<u8>]) -> Option<Vec<Node>> {
    let mut order: Vec<u32> = (0..tokens.len() as u32).collect();
    order.sort_unstable_by(|&a, &b| tokens[a as usize].cmp(&tokens[b as usize]));
    if order
        .windows(2)
        .any(|pair| tokens[pair[0] as usize] == tokens[pair[1] as usize])
    {
        return None;
    }
    let mut tree = Tree {
        nodes: vec![FREE; BLOCK],
        free: vec![[0; 4]],
        bases: vec![[u64::MAX; 4]],
    };
    // Nodes whose children are not placed yet: the tokens below them, and how many bytes they share.
    let mut waiting = vec![(None, 0, order.len(), 0)];
    let mut children: Vec<(u8, usize, usize)> = Vec::new();
    while let Some((node, mut start, end, depth)) = waiting.pop() {
        if let Some(node) = node {
            if tokens[order[start] as usize].len() == depth {
                tree.set(node, TOKEN | u64::from(order[start]) << 32);
                start += 1;
            }
        }
        children.clear();
        for (i, &id) in order[start..end].iter().enumerate() {
            let byte = tokens[id as usize][depth];
            match children.last_mut() {
                Some(last) if last.0 == byte => last.2 = start + i + 1,
                _ => children.push((byte, start + i, start + i + 1)),
            }
        }
        if children.is_empty() {
            continue;
        }
        let base = tree.room(&children);
        if let Some(node) = node {
            tree.set(node, base as u64);
        }
        for &(byte, start, end) in &children {
            let child = base ^ usize::from(byte);
            tree.set(child, USED | u64::from(byte) << 48);
            tree.free[child / BLOCK][child % BLOCK / 64] &= !(1 << (child % 64));
            waiting.push((Some(child), start, end, depth + 1));
        }
    }
    Some(tree.nodes)
}

/// A set of places in a block.
type Places = [u64; 4];

struct Tree {
    nodes: Vec<Node>,
    /// For each block the places that are free, and those that no node has as its base.
    free: Vec<Places>,
    bases: Vec<Places>,
}

impl Tree {
    fn set(&mut self, node: usize, bits: u64) {
        self.nodes[node].0 |= bits;
    }

    /// Takes a base for which the places of all children are free.
    fn room(&mut self, children: &[(u8, usize, usize)]) -> usize {
        let first = self.free.len().saturating_sub(OPEN_BLOCKS);
        for block in first..=self.free.len() {
            if block == self.free.len() {
                self.nodes.resize(self.nodes.len() + BLOCK, FREE);
                self.free.push([u64::MAX; 4]);
                self.bases.push([u64::MAX; 4]);
            }
            let mut good = self.bases[block];
            for &(byte, _, _) in children {
                let moved = moved(&self.free[block], byte);
                for (good, moved) in good.iter_mut().zip(moved) {
                    *good &= moved;
                }
            }
            if let Some(word) = good.iter().position(|word| *word != 0) {
                let place = good[word].trailing_zeros() as usize;
                self.bases[block][word] &= !(1 << place);
                return block * BLOCK + word * 64 + place;
            }
        }
        unreachable!("a new block has room for all bytes")
    }
}

/// The places `p` for which `p ^ byte` is in a set.
fn moved(places: &Places, byte: u8) -> Places {
    const EVEN: [u64; 6] = [
        0x5555_5555_5555_5555,
        0x3333_3333_3333_3333,
        0x0f0f_0f0f_0f0f_0f0f,
        0x00ff_00ff_00ff_00ff,
        0x0000_ffff_0000_ffff,
        0x0000_0000_ffff_ffff,
    ];
    std::array::from_fn(|i| {
        let mut word = places[i ^ usize::from(byte >> 6)];
        for (bit, even) in EVEN.iter().enumerate() {
            if byte >> bit & 1 == 1 {
                word = (word & even) << (1 << bit) | word >> (1 << bit) & even;
            }
        }
        word
    })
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

const VALUES: [u8; 256] = {
    let mut values = [u8::MAX; 256];
    let mut i = 0;
    while i < DIGITS.len() {
        values[DIGITS[i] as usize] = i as u8;
        i += 1;
    }
    values
};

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
    for &digit in digits {
        let value = VALUES[usize::from(digit)];
        if value == u8::MAX {
            return None;
        }
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0).then_some(out)
}
