//! Counts the DNA fragments of a made-up sequence in hash tables (Benchmarks
//! Game). The sequence comes from the game's own generator and is made in memory
//! instead of being read from a file. One thread counts each fragment length.
use std::collections::HashMap;
use std::thread;

// A, C, T and G are 0, 1, 2 and 3: bits 1 and 2 of their ASCII codes.
const LETTERS: [char; 4] = ['A', 'C', 'T', 'G'];

fn make_sequence(length: usize) -> Vec<u8> {
    let mut seed = 42u32;
    let mut out = Vec::with_capacity(length);
    for _ in 0..length {
        seed = (seed * 3877 + 29573) % 139968;
        let point = seed as f64 / 139968.0;
        out.push(if point < 0.3029549426680 {
            0
        } else if point < 0.3029549426680 + 0.1979883004921 {
            1
        } else if point < 0.3029549426680 + 0.1979883004921 + 0.1975473066391 {
            3
        } else {
            2
        });
    }
    out
}

fn count(sequence: &[u8], length: usize) -> HashMap<u64, u32> {
    let mask = (1u64 << (2 * length)) - 1;
    let mut counts = HashMap::new();
    let mut key = 0;
    for (i, letter) in sequence.iter().enumerate() {
        key = (key << 2 | *letter as u64) & mask;
        if i >= length - 1 {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
}

fn name(key: u64, length: usize) -> String {
    (0..length)
        .rev()
        .map(|place| LETTERS[(key >> (2 * place) & 3) as usize])
        .collect()
}

fn key_of(text: &str) -> u64 {
    text.bytes()
        .fold(0, |key, byte| key << 2 | (byte >> 1 & 3) as u64)
}

fn shares(counts: &HashMap<u64, u32>, length: usize) -> String {
    let total: u32 = counts.values().sum();
    let mut rows: Vec<_> = counts.iter().collect();
    rows.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    rows.iter()
        .map(|(key, seen)| {
            let share = 100.0 * **seen as f64 / total as f64;
            format!("{}:{share:.3}", name(**key, length))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn report(sequence: &[u8], fragment: &str) -> String {
    let length = fragment.len();
    let counts = count(sequence, length);
    if length <= 2 {
        return shares(&counts, length);
    }
    format!("{fragment}:{}", counts.get(&key_of(fragment)).unwrap_or(&0))
}

fn main() {
    let length = std::env::args().nth(1).unwrap().parse().unwrap();
    let sequence = make_sequence(length);
    let fragments = [
        "A",
        "AA",
        "GGT",
        "GGTA",
        "GGTATT",
        "GGTATTTTAATT",
        "GGTATTTTAATTTATAGT",
    ];
    let parts: Vec<String> = thread::scope(|scope| {
        let threads = fragments.map(|fragment| scope.spawn(|| report(&sequence, fragment)));
        threads
            .into_iter()
            .map(|part| part.join().unwrap())
            .collect()
    });
    println!("k_nucleotide length={length} {}", parts.join(" "));
}
