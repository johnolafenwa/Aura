//! Packs text into fewer bits with Huffman's codes, and unpacks it again.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// A leaf holds a byte. Any other node holds the positions of two more nodes.
#[derive(Clone, Copy)]
enum Tree {
    Leaf(u8),
    Branch(usize, usize),
}

#[derive(Clone, Copy, Default)]
struct Code {
    bits: u64,
    length: u32,
}

fn build_tree(data: &[u8]) -> Vec<Tree> {
    let mut counts = [0; 256];
    for &byte in data {
        counts[byte as usize] += 1;
    }
    let mut nodes = Vec::new();
    let mut heap = BinaryHeap::new();
    for byte in 0..=255 {
        if counts[byte as usize] > 0 {
            heap.push(Reverse((counts[byte as usize], nodes.len())));
            nodes.push(Tree::Leaf(byte));
        }
    }
    while heap.len() > 1 {
        let Reverse((first_weight, first)) = heap.pop().unwrap();
        let Reverse((second_weight, second)) = heap.pop().unwrap();
        heap.push(Reverse((first_weight + second_weight, nodes.len())));
        nodes.push(Tree::Branch(first, second));
    }
    nodes
}

fn find_codes(nodes: &[Tree], at: usize, code: Code, codes: &mut [Code]) {
    match nodes[at] {
        Tree::Leaf(byte) => codes[byte as usize] = code,
        Tree::Branch(left, right) => {
            let length = code.length + 1;
            find_codes(
                nodes,
                left,
                Code {
                    bits: code.bits << 1,
                    length,
                },
                codes,
            );
            find_codes(
                nodes,
                right,
                Code {
                    bits: code.bits << 1 | 1,
                    length,
                },
                codes,
            );
        }
    }
}

fn pack(data: &[u8], codes: &[Code]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut waiting = 0u64;
    let mut held = 0;
    for &byte in data {
        let code = codes[byte as usize];
        waiting = waiting << code.length | code.bits;
        held += code.length;
        while held >= 8 {
            held -= 8;
            out.push((waiting >> held) as u8);
        }
        waiting &= (1 << held) - 1;
    }
    if held > 0 {
        out.push((waiting << (8 - held)) as u8);
    }
    out
}

fn unpack(packed: &[u8], nodes: &[Tree], size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let root = nodes.len() - 1;
    let mut at = root;
    for byte in packed {
        for shift in 0..8 {
            if let Tree::Branch(left, right) = nodes[at] {
                at = if byte >> (7 - shift) & 1 == 1 {
                    right
                } else {
                    left
                };
            }
            if let Tree::Leaf(value) = nodes[at] {
                out.push(value);
                at = root;
                if out.len() == size {
                    return out;
                }
            }
        }
    }
    out
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 167 };
    // Low letters are far more common than high ones.
    let data: Vec<u8> = (0..size)
        .map(|_| {
            let letter = rng.next();
            (97 + letter % (1 + rng.next() % 26)) as u8
        })
        .collect();
    let nodes = build_tree(&data);
    let mut codes = vec![Code::default(); 256];
    find_codes(&nodes, nodes.len() - 1, Code::default(), &mut codes);
    let packed = pack(&data, &codes);
    let mut checksum = 0;
    for &byte in &packed {
        checksum = (checksum * 31 + byte as u64) % 1000000007;
    }
    let longest = codes.iter().map(|code| code.length).max().unwrap();
    let same = unpack(&packed, &nodes, size) == data;
    println!(
        "huffman_pack size={size} packed={} longest={longest} checksum={checksum} same={same}",
        packed.len()
    );
}
