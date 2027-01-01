// The Computer Language Benchmarks Game
// https://salsa.debian.org/benchmarksgame-team/benchmarksgame/
//
// Contributed by Henry Jayakusuma
// Inspired by C++ #6 SIMD implementation by Andrei Simion
// Requires SSE3 and SSE4 instruction set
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
// Changed for this suite: it prints one line, turns on SSE4.1 for the
// functions that need it instead of for the whole build, and has NEON versions
// of the two shuffles and the byte read.

use rayon::prelude::*;
#[cfg(target_arch = "aarch64")]
use std::arch::aarch64::{uint8x16_t, vqtbl1q_u8};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::{__m128i, _mm_shuffle_epi8};
use std::cmp::max;
use std::mem::transmute;

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "sse4.1")]
fn shuffle(array: u128, mask: u128) -> u128 {
    unsafe {
        transmute::<__m128i, u128>(_mm_shuffle_epi8(
            transmute::<u128, __m128i>(array),
            transmute::<u128, __m128i>(mask),
        ))
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
#[target_feature(enable = "neon")]
fn shuffle(array: u128, mask: u128) -> u128 {
    unsafe {
        transmute::<uint8x16_t, u128>(vqtbl1q_u8(
            transmute::<u128, uint8x16_t>(array),
            transmute::<u128, uint8x16_t>(mask),
        ))
    }
}

#[inline(always)]
fn reverse_array(array: u128, num_to_reverse: usize) -> u128 {
    const MASK: [u128; 16] = [
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01_00,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_00_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_00_01_02,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_00_01_02_03,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_00_01_02_03_04,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_00_01_02_03_04_05,
        0x0F_0E_0D_0C_0B_0A_09_08_07_00_01_02_03_04_05_06,
        0x0F_0E_0D_0C_0B_0A_09_08_00_01_02_03_04_05_06_07,
        0x0F_0E_0D_0C_0B_0A_09_00_01_02_03_04_05_06_07_08,
        0x0F_0E_0D_0C_0B_0A_00_01_02_03_04_05_06_07_08_09,
        0x0F_0E_0D_0C_0B_00_01_02_03_04_05_06_07_08_09_0A,
        0x0F_0E_0D_0C_00_01_02_03_04_05_06_07_08_09_0A_0B,
        0x0F_0E_0D_00_01_02_03_04_05_06_07_08_09_0A_0B_0C,
        0x0F_0E_00_01_02_03_04_05_06_07_08_09_0A_0B_0C_0D,
        0x0F_00_01_02_03_04_05_06_07_08_09_0A_0B_0C_0D_0E,
        0x00_01_02_03_04_05_06_07_08_09_0A_0B_0C_0D_0E_0F,
    ];
    unsafe { shuffle(array, *MASK.get_unchecked(num_to_reverse)) }
}

#[inline(always)]
fn rotate_array(array: u128, num_to_rotate: usize) -> u128 {
    const MASK: [u128; 16] = [
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01_00,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_00_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_00_02_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_00_03_02_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_00_04_03_02_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_06_00_05_04_03_02_01,
        0x0F_0E_0D_0C_0B_0A_09_08_07_00_06_05_04_03_02_01,
        0x0F_0E_0D_0C_0B_0A_09_08_00_07_06_05_04_03_02_01,
        0x0F_0E_0D_0C_0B_0A_09_00_08_07_06_05_04_03_02_01,
        0x0F_0E_0D_0C_0B_0A_00_09_08_07_06_05_04_03_02_01,
        0x0F_0E_0D_0C_0B_00_0A_09_08_07_06_05_04_03_02_01,
        0x0F_0E_0D_0C_00_0B_0A_09_08_07_06_05_04_03_02_01,
        0x0F_0E_0D_00_0C_0B_0A_09_08_07_06_05_04_03_02_01,
        0x0F_0E_00_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01,
        0x0F_00_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01,
        0x00_0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01,
    ];
    unsafe { shuffle(array, *MASK.get_unchecked(num_to_rotate)) }
}

#[inline(always)]
fn get<const IMM8: i32>(array: u128) -> i32 {
    ((array >> (8 * IMM8)) & 0xFF) as i32
}

#[inline(always)]
fn forced_indexing(array: u128, idx: u8) -> u8 {
    unsafe { *transmute::<u128, [u8; 16]>(array).get_unchecked(idx as usize) }
}

#[inline(always)]
fn advance_array(mut array: u128, count: &mut [u8; 16]) -> u128 {
    for layer in 1..16 {
        array = rotate_array(array, layer);
        count[layer] += 1;
        if count[layer] <= layer as u8 {
            break;
        }
        count[layer] = 0;
    }
    array
}

// Always inlined callees take on this function's instructions.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn run_block(mut current: u128, mut count: [u8; 16], n: usize, rotate_count: usize) -> (i32, i32) {
    // Calculating checksum and max_rev
    let mut checksum = 0;
    let mut max_rev = 0;
    while count[n - 2] == rotate_count as u8 {
        let mut tmp = current;
        let mut rev_count = 0;
        let mut first = get::<0>(tmp) as u8;
        if first > 0 {
            while first > 0 {
                let next = forced_indexing(tmp, first);
                tmp = reverse_array(tmp, first as usize);
                first = next;
                rev_count += 1;
            }
            // Bit hack: conditional negation, oddly impactful on performance
            checksum += (rev_count ^ -(count[1] as i32)) + count[1] as i32;
            max_rev = max(max_rev, rev_count);
        }
        current = advance_array(current, &mut count);
    }
    (checksum, max_rev)
}

fn fannkuchredux(n: usize) -> (i32, i32) {
    assert!(n <= 16);
    let mut current = 0x0F_0E_0D_0C_0B_0A_09_08_07_06_05_04_03_02_01_00;
    let count = [0u8; 16];

    // Trivial cases, not implemented
    if n == 0 {
        return (0, 0);
    }
    if n == 1 {
        return (0, 0);
    }
    if n == 2 {
        return (-1, 1);
    }

    // Divide work blocks for each n element rotation
    let mut arrays = vec![current];
    for _ in 1..n {
        current = rotate_array(current, n - 1);
        arrays.push(current);
    }
    (0..n)
        .into_par_iter()
        .map(|rotate_count| {
            let mut current = arrays[rotate_count];
            let mut count = count.clone();
            count[n - 1] = rotate_count as u8;

            // Divide work blocks for each n - 1 element rotation
            let mut arrays = vec![current];
            for _ in 1..n - 1 {
                current = rotate_array(current, n - 2);
                arrays.push(current);
            }
            (0..n - 1)
                .into_par_iter()
                .map(|rotate_count| {
                    let current = arrays[rotate_count];
                    let mut count = count.clone();
                    count[n - 2] = rotate_count as u8;

                    // SAFETY: main checked that the CPU has these instructions.
                    unsafe { run_block(current, count, n, rotate_count) }
                })
                .reduce(
                    || (0, 0),
                    |(cs1, mr1), (cs2, mr2)| (cs1 + cs2, max(mr1, mr2)),
                )
        })
        .reduce(
            || (0, 0),
            |(cs1, mr1), (cs2, mr2)| (cs1 + cs2, max(mr1, mr2)),
        )
}

pub fn main() {
    #[cfg(target_arch = "x86_64")]
    assert!(std::is_x86_feature_detected!("sse4.1"));
    let n = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(7);
    let (checksum, max_rev) = fannkuchredux(n);
    println!("fannkuch_redux n={n} checksum={checksum} max_flips={max_rev}");
}
