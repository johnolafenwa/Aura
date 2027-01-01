// The Computer Language Benchmarks Game
// https://salsa.debian.org/benchmarksgame-team/benchmarksgame/
//
// contributed by Alexander
//
// Copyright (c) 2004-2008 Brent Fulgham, 2005-2025 Isaac Gouy
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
// * Redistributions of source code must retain the above copyright notice,
//   this list of conditions and the following disclaimer.
// * Redistributions in binary form must reproduce the above copyright notice,
//   this list of conditions and the following disclaimer in the documentation
//   and/or other materials provided with the distribution.
// * Neither the name "The Computer Language Benchmarks Game" nor the name "The
//   Benchmarks Game" nor the name "The Computer Language Shootout Benchmarks"
//   nor the names of its contributors may be used to endorse or promote products
//   derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
// ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Changed for this suite: it makes the sequence in memory instead of
// reading it, prints one line, starts scoped threads because tokio-threadpool is
// no longer maintained, and drops the traits that only the old crates needed.

use std::thread;

type Map<T> = hashbrown::HashMap<T, u32>;

trait ShlXorMsk<T> {
    fn from_u64(x: u64) -> T;
    fn sh(a: T, x: u8, m: T) -> T;
    fn mask(len: usize) -> T;
}

impl ShlXorMsk<u8> for u8 {
    fn from_u64(x: u64) -> u8 {
        x as u8
    }
    fn sh(a: u8, x: u8, m: u8) -> u8 {
        m & (a << 2) | x
    }
    fn mask(len: usize) -> u8 {
        ((1u16 << 2 * len) - 1) as u8
    }
}

impl ShlXorMsk<u16> for u16 {
    fn from_u64(x: u64) -> u16 {
        x as u16
    }
    fn sh(a: u16, x: u8, m: u16) -> u16 {
        m & (a << 2) | (x as u16)
    }
    fn mask(len: usize) -> u16 {
        ((1u32 << 2 * len) - 1) as u16
    }
}

impl ShlXorMsk<u32> for u32 {
    fn from_u64(x: u64) -> u32 {
        x as u32
    }
    fn sh(a: u32, x: u8, m: u32) -> u32 {
        m & (a << 2) | (x as u32)
    }
    fn mask(len: usize) -> u32 {
        ((1u64 << 2 * len) - 1) as u32
    }
}

impl ShlXorMsk<u64> for u64 {
    fn from_u64(x: u64) -> u64 {
        x as u64
    }
    fn sh(a: u64, x: u8, m: u64) -> u64 {
        m & (a << 2) | (x as u64)
    }
    fn mask(len: usize) -> u64 {
        (1u64 << 2 * len) - 1
    }
}

fn match_key(k: u8) -> char {
    match k {
        0b00 => 'A',
        0b01 => 'C',
        0b10 => 'T',
        0b11 => 'G',
        _ => '_',
    }
}

fn stat(h: Map<u8>, seq_len: usize) -> String {
    let total = h.values().sum::<u32>();
    let mut rows: Vec<(u8, u32)> = h.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    rows.into_iter()
        .map(|(k, v)| {
            let share = 100.0 * v as f64 / total as f64;
            if seq_len == 1 {
                format!("{}:{share:.3}", match_key(k))
            } else {
                format!("{}{}:{share:.3}", match_key(k >> 2), match_key(0b11 & k))
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn found<T: Default + std::hash::Hash + std::cmp::Eq + ShlXorMsk<T> + Copy>(
    h: Map<T>,
    seq: &str,
) -> String {
    let mask = T::from_u64((1u64 << (2 * seq.len() as u32)) - 1);
    let k = seq
        .to_ascii_lowercase()
        .as_bytes()
        .iter()
        .map(|x| 0b11u8 & x >> 1)
        .fold(T::default(), |acc, x| T::sh(acc, x, mask));
    format!("{}:{}", seq, h.get(&k).unwrap_or(&0))
}

fn freq<T: Default + std::hash::Hash + std::cmp::Eq + ShlXorMsk<T> + Copy>(
    s_vec: &[u8],
    len: usize,
) -> Map<T> {
    let mut h = Map::default();
    let mask = T::mask(len);
    let mut it = s_vec.iter();
    let mut a = it
        .by_ref()
        .take(len - 1)
        .fold(T::default(), |acc, &x| T::sh(acc, x, mask));
    for &x in it {
        a = T::sh(a, x, mask);
        *h.entry(a).or_insert(0) += 1;
    }
    h
}

fn make_seq(length: usize) -> Vec<u8> {
    let mut seed = 42u32;
    (0..length)
        .map(|_| {
            seed = (seed * 3877 + 29573) % 139968;
            let point = seed as f64 / 139968.0;
            if point < 0.3029549426680 {
                0
            } else if point < 0.3029549426680 + 0.1979883004921 {
                1
            } else if point < 0.3029549426680 + 0.1979883004921 + 0.1975473066391 {
                3
            } else {
                2
            }
        })
        .collect()
}

fn main() {
    let length = std::env::args().nth(1).unwrap().parse().unwrap();
    let s_vec = make_seq(length);
    let s = &s_vec[..];
    let parts = thread::scope(|scope| {
        let f7 = scope.spawn(|| found::<u64>(freq(s, 18), "GGTATTTTAATTTATAGT"));
        let f6 = scope.spawn(|| found::<u32>(freq(s, 12), "GGTATTTTAATT"));
        let f5 = scope.spawn(|| found::<u16>(freq(s, 6), "GGTATT"));
        let f4 = scope.spawn(|| found::<u8>(freq(s, 4), "GGTA"));
        let f3 = scope.spawn(|| found::<u8>(freq(s, 3), "GGT"));
        let f2 = scope.spawn(|| stat(freq(s, 2), 2));
        let f1 = scope.spawn(|| stat(freq(s, 1), 1));
        [f1, f2, f3, f4, f5, f6, f7].map(|part| part.join().unwrap())
    });
    println!("k_nucleotide length={length} {}", parts.join(" "));
}
