//! Packs text into fewer bits with Huffman's codes a word at a time, and unpacks it with
//! a table that gives a whole letter for the next twelve bits.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const TABLE_BITS: u32 = 12;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy, Default)]
struct Code {
    bits: u64,
    length: u32,
}

/// The two children of each inner node; positions below 256 are bytes.
fn build_tree(data: &[u8]) -> Vec<(usize, usize)> {
    let mut counts = [0u64; 256];
    for &byte in data {
        counts[byte as usize] += 1;
    }
    let mut heap = BinaryHeap::new();
    // Ties go to the leaves in byte order, and then to the older node.
    for (byte, &count) in counts.iter().enumerate() {
        if count > 0 {
            heap.push(Reverse((count, byte)));
        }
    }
    let mut nodes = Vec::new();
    while heap.len() > 1 {
        let Reverse((first_weight, first)) = heap.pop().unwrap();
        let Reverse((second_weight, second)) = heap.pop().unwrap();
        heap.push(Reverse((first_weight + second_weight, 256 + nodes.len())));
        nodes.push((first, second));
    }
    nodes
}

fn pack(data: &[u8], codes: &[Code; 256]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut waiting = 0u64;
    let mut held = 0;
    for &byte in data {
        let code = codes[byte as usize];
        if held + code.length > 64 {
            // The top bits of the word are the oldest.
            let whole = held / 8 * 8;
            let bytes = (waiting << (64 - held)).to_be_bytes();
            out.extend_from_slice(&bytes[..whole as usize / 8]);
            held -= whole;
        }
        waiting = waiting << code.length | code.bits;
        held += code.length;
    }
    if held > 0 {
        let bytes = (waiting << (64 - held)).to_be_bytes();
        out.extend_from_slice(&bytes[..held.div_ceil(8) as usize]);
    }
    out
}

fn unpack(packed: &[u8], codes: &[Code; 256], nodes: &[(usize, usize)], size: usize) -> Vec<u8> {
    let mut table = vec![(0u8, 0u8); 1 << TABLE_BITS];
    for (byte, code) in codes.iter().enumerate() {
        if code.length > 0 && code.length <= TABLE_BITS {
            let first = (code.bits as usize) << (TABLE_BITS - code.length);
            let last = first + (1 << (TABLE_BITS - code.length));
            table[first..last].fill((byte as u8, code.length as u8));
        }
    }
    let mut out = Vec::with_capacity(size);
    let mut padded = packed.to_vec();
    padded.resize(packed.len() + 8, 0);
    let mut at = 0usize;
    while out.len() < size {
        let bytes = padded[at / 8..at / 8 + 8].try_into().unwrap();
        let mut word = u64::from_be_bytes(bytes) << (at % 8);
        // At least 57 bits are there, enough for four letters.
        for _ in 0..4 {
            let (byte, length) = table[(word >> (64 - TABLE_BITS)) as usize];
            if length == 0 || out.len() == size {
                break;
            }
            out.push(byte);
            word <<= length;
            at += length as usize;
        }
        if out.len() < size && table[(word >> (64 - TABLE_BITS)) as usize].1 == 0 {
            // A rare long code: walk the tree.
            let mut node = 255 + nodes.len();
            while node >= 256 {
                let bit = padded[at / 8] >> (7 - at % 8) & 1;
                node = if bit == 1 {
                    nodes[node - 256].1
                } else {
                    nodes[node - 256].0
                };
                at += 1;
            }
            out.push(node as u8);
        }
    }
    out
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 167 };
    let data: Vec<u8> = (0..size)
        .map(|_| {
            let letter = rng.next();
            (97 + letter % (1 + rng.next() % 26)) as u8
        })
        .collect();
    let nodes = build_tree(&data);
    let mut codes = [Code::default(); 256];
    let mut open = vec![(255 + nodes.len(), Code::default())];
    while let Some((node, code)) = open.pop() {
        if node < 256 {
            codes[node] = code;
            continue;
        }
        let length = code.length + 1;
        open.push((
            nodes[node - 256].0,
            Code {
                bits: code.bits << 1,
                length,
            },
        ));
        open.push((
            nodes[node - 256].1,
            Code {
                bits: code.bits << 1 | 1,
                length,
            },
        ));
    }
    let packed = pack(&data, &codes);
    let mut checksum = 0;
    for &byte in &packed {
        checksum = (checksum * 31 + byte as u64) % 1000000007;
    }
    let longest = codes.iter().map(|code| code.length).max().unwrap();
    let same = unpack(&packed, &codes, &nodes, size) == data;
    println!(
        "huffman_pack size={size} packed={} longest={longest} checksum={checksum} same={same}",
        packed.len()
    );
}
