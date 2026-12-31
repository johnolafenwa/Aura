//! The loops over numbers. Each is plain code over fixed groups of lanes that the
//! compiler turns into vector instructions, compiled for several processors.

use crate::floats::RangeError;
use crate::kinds::BLOCK;
use multiversion::multiversion;

const ABS: u32 = 0x7FFF_FFFF;
const INFINITY: u32 = 0x7F80_0000;
/// Two to the 24: every float16 and every product of a code and a scale is a whole
/// number of its inverse.
const GRID: f32 = 16_777_216.0;
/// Sums of multiples of 2^-24 up to this size are exact in float64.
const EXACT: f64 = 536_870_912.0;
const LANES: usize = 16;

type Bytes4 = [u8; 4];
type Bytes2 = [u8; 2];

#[inline(always)]
fn widen_half(half: u16) -> f32 {
    let half = u32::from(half);
    let sign = (half & 0x8000) << 16;
    let size = (half & 0x7FFF) << 13;
    let exponent = size & 0x0F80_0000;
    let normal = size + (112 << 23);
    // A subnormal number becomes the fraction of 2^-14, which is then taken away.
    let subnormal = (f32::from_bits(size + (113 << 23)) - f32::from_bits(113 << 23)).to_bits();
    let special = size | INFINITY;
    let wide = if exponent == 0 { subnormal } else { normal };
    let wide = if exponent == 0x0F80_0000 {
        special
    } else {
        wide
    };
    f32::from_bits(sign | wide)
}

#[inline(always)]
fn narrow_half(number: f32) -> u16 {
    let bits = number.to_bits();
    let sign = (bits >> 16) & 0x8000;
    let size = bits & ABS;
    // To the nearest, ties to even: just under a half is added, and one more to odd ones.
    let normal = size.wrapping_sub(112 << 23);
    let normal = normal.wrapping_add(0xFFF + ((normal >> 13) & 1)) >> 13;
    let normal = normal.min(0x7C00);
    // Next to 0.5 a float32 has steps of 2^-24, so that the addition rounds.
    let subnormal = (f32::from_bits(size) + 0.5)
        .to_bits()
        .wrapping_sub(0.5f32.to_bits());
    let nan = 0x7C00 | ((size >> 13) & 0x3FF).max(1);
    let half = if size < 0x3880_0000 {
        subnormal
    } else {
        normal
    };
    let half = if size >= 0x4780_0000 { 0x7C00 } else { half };
    let half = if size > INFINITY { nan } else { half };
    (sign | half) as u16
}

#[inline(always)]
fn narrow_brain(number: f32) -> u16 {
    let bits = number.to_bits();
    let rounded = (bits.wrapping_add(0x7FFF + ((bits >> 16) & 1))) >> 16;
    let nan = (bits >> 16) | 0x40;
    (if bits & ABS > INFINITY { nan } else { rounded }) as u16
}

pub fn decode_f16(data: &[Bytes2], numbers: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if halves::is_supported() {
        // SAFETY: the processor has the instructions.
        return unsafe { halves::decode(data, numbers) };
    }
    decode_f16_plain(data, numbers);
}

/// Stores numbers as float16 and gives back how many were clipped.
pub fn encode_f16(numbers: &[f32], data: &mut [Bytes2]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if halves::is_supported() {
        // SAFETY: the processor has the instructions.
        return unsafe { halves::encode(numbers, data) };
    }
    encode_f16_plain(numbers, data)
}

/// The conversions of the processor. They change the fraction of a NaN, so that groups
/// with one go to the plain functions.
#[cfg(target_arch = "x86_64")]
mod halves {
    use super::{decode_f16_plain, encode_f16_plain, Bytes2, ABS};
    use std::arch::x86_64::*;

    const LANES: usize = 16;

    pub fn is_supported() -> bool {
        is_x86_feature_detected!("avx512f")
    }

    #[target_feature(enable = "avx512f")]
    pub fn decode(data: &[Bytes2], numbers: &mut [f32]) {
        let (groups, rest) = data.as_chunks::<LANES>();
        let (wide, wide_rest) = numbers.as_chunks_mut::<LANES>();
        let mut has_nan = 0;
        for (wide, group) in wide.iter_mut().zip(groups) {
            // SAFETY: a group has 32 bytes, and 16 numbers have room for 64.
            unsafe {
                let found = _mm512_cvtph_ps(_mm256_loadu_si256(group.as_ptr().cast()));
                has_nan |= _mm512_cmp_ps_mask::<_CMP_UNORD_Q>(found, found);
                _mm512_storeu_ps(wide.as_mut_ptr(), found);
            }
        }
        if has_nan != 0 {
            decode_f16_plain(groups.as_flattened(), wide.as_flattened_mut());
        }
        decode_f16_plain(rest, wide_rest);
    }

    #[target_feature(enable = "avx512f")]
    pub fn encode(numbers: &[f32], data: &mut [Bytes2]) -> u32 {
        let (groups, rest) = numbers.as_chunks::<LANES>();
        let (narrow, narrow_rest) = data.as_chunks_mut::<LANES>();
        // The largest float32 that is not infinite as a float16.
        let limit = _mm512_set1_epi32(0x477F_EFFF);
        let abs = _mm512_set1_epi32(ABS as i32);
        let mut is_special = 0;
        for (narrow, group) in narrow.iter_mut().zip(groups) {
            // SAFETY: a group has 64 bytes, and 16 pairs have room for 32.
            unsafe {
                let found = _mm512_loadu_ps(group.as_ptr());
                let size = _mm512_and_si512(_mm512_castps_si512(found), abs);
                is_special |= _mm512_cmpgt_epi32_mask(size, limit);
                let halves = _mm512_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(found);
                _mm256_storeu_si256(narrow.as_mut_ptr().cast(), halves);
            }
        }
        // Clipped numbers are counted there too.
        let clipped = if is_special == 0 {
            0
        } else {
            encode_f16_plain(groups.as_flattened(), narrow.as_flattened_mut())
        };
        clipped + encode_f16_plain(rest, narrow_rest)
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
fn decode_f16_plain(data: &[Bytes2], numbers: &mut [f32]) {
    for (number, bytes) in numbers.iter_mut().zip(data) {
        *number = widen_half(u16::from_le_bytes(*bytes));
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt"
))]
pub fn decode_bf16(data: &[Bytes2], numbers: &mut [f32]) {
    for (number, bytes) in numbers.iter_mut().zip(data) {
        *number = f32::from_bits(u32::from(u16::from_le_bytes(*bytes)) << 16);
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn decode_i8(data: &[u8], numbers: &mut [f32]) {
    for (number, &byte) in numbers.iter_mut().zip(data) {
        *number = f32::from(byte as i8);
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn decode_q8(data: &[[u8; 34]], numbers: &mut [[f32; BLOCK]]) {
    for (numbers, block) in numbers.iter_mut().zip(data) {
        let scale = widen_half(u16::from_le_bytes([block[0], block[1]]));
        for i in 0..BLOCK {
            numbers[i] = f32::from(block[2 + i] as i8) * scale;
        }
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn decode_q4(data: &[[u8; 18]], numbers: &mut [[f32; BLOCK]]) {
    for (numbers, block) in numbers.iter_mut().zip(data) {
        let block = one_by_one(block);
        let scale = widen_half(u16::from_le_bytes([block[0], block[1]]));
        let mut codes = [0u8; BLOCK];
        for i in 0..BLOCK / 2 {
            codes[i] = block[2 + i] & 15;
        }
        for i in 0..BLOCK / 2 {
            codes[BLOCK / 2 + i] = block[2 + i] >> 4;
        }
        for i in 0..BLOCK {
            numbers[i] = f32::from(codes[i].wrapping_sub(8) as i8) * scale;
        }
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
fn encode_f16_plain(numbers: &[f32], data: &mut [Bytes2]) -> u32 {
    let mut clipped = 0;
    for (bytes, &number) in data.iter_mut().zip(numbers) {
        let size = number.to_bits() & ABS;
        *bytes = narrow_half(number).to_le_bytes();
        // From 65520 on.
        clipped += u32::from(size >= 0x477F_F000) & u32::from(size < INFINITY);
    }
    clipped
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn encode_bf16(numbers: &[f32], data: &mut [Bytes2]) -> u32 {
    let mut clipped = 0;
    for (bytes, &number) in data.iter_mut().zip(numbers) {
        let size = number.to_bits() & ABS;
        *bytes = narrow_brain(number).to_le_bytes();
        clipped += u32::from(size >= 0x7F7F_8000) & u32::from(size < INFINITY);
    }
    clipped
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn encode_i8(numbers: &[f32], data: &mut [u8]) -> u32 {
    let mut clipped = 0;
    for (byte, &number) in data.iter_mut().zip(numbers) {
        let limited = if number > -128.0 { number } else { -128.0 };
        let limited = if limited < 127.0 { limited } else { 127.0 };
        *byte = low_byte(if number.is_nan() { 0.0 } else { limited });
        clipped += u32::from(!(-128.5..127.5).contains(&number));
    }
    clipped
}

/// The low byte of the nearest integer, ties to even, of a number below 2^22.
#[inline(always)]
fn low_byte(number: f32) -> u8 {
    // From 2^23 to 2^24 the last bit of a float32 counts ones.
    (number + 12_582_912.0).to_bits() as u8
}

/// A block that the compiler cannot mix with the next ones. Without this it turns the loop
/// over blocks into vectors, which gather their numbers from many places, and not the
/// loops inside of it.
#[inline(always)]
fn one_by_one<T>(block: &T) -> &T {
    std::hint::black_box(block)
}

/// Blocks are encoded in groups, and each step is a loop over the whole group.
const GROUP: usize = 64;

/// The scales of a group of blocks, before they are stored.
#[derive(Clone, Copy)]
struct Scales {
    exact: [f32; GROUP],
    halves: [u16; GROUP],
    inverses: [f32; GROUP],
}

impl Scales {
    const NONE: Scales = Scales {
        exact: [0.0; GROUP],
        halves: [0; GROUP],
        inverses: [0.0; GROUP],
    };

    /// Finds the stored scales and the inverses. The first block that cannot be stored
    /// gives the error. Its scale is not finite if one of its numbers is not.
    #[inline(always)]
    fn finish(&mut self, count: usize) -> Result<(), RangeError> {
        let mut wrong = false;
        for i in 0..GROUP {
            let scale = self.exact[i];
            self.halves[i] = narrow_half(scale);
            wrong |= self.halves[i] & 0x7C00 == 0x7C00;
            // Up to 2^-128 the inverse is infinite.
            let is_tiny = scale.abs() <= f32::from_bits(1 << 21);
            self.inverses[i] = if is_tiny { 0.0 } else { 1.0 / scale };
        }
        if !wrong {
            return Ok(());
        }
        let scales = self.exact[..count].iter().zip(&self.halves);
        for (scale, half) in scales {
            if !scale.is_finite() {
                return Err(RangeError::NotFinite);
            }
            if half & 0x7C00 == 0x7C00 {
                return Err(RangeError::ScaleTooLarge);
            }
        }
        Ok(())
    }
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn encode_q8(numbers: &[[f32; BLOCK]], data: &mut [[u8; 34]]) -> Result<(), RangeError> {
    for (data, numbers) in data.chunks_mut(GROUP).zip(numbers.chunks(GROUP)) {
        let mut scales = Scales::NONE;
        for (scale, numbers) in scales.exact.iter_mut().zip(numbers) {
            let numbers = one_by_one(numbers);
            let mut largest = 0;
            for number in numbers {
                largest = largest.max((number.to_bits() & ABS) as i32);
            }
            *scale = f32::from_bits(largest as u32) / 127.0;
        }
        scales.finish(numbers.len())?;
        for (i, (block, numbers)) in data.iter_mut().zip(numbers).enumerate() {
            block[..2].copy_from_slice(&scales.halves[i].to_le_bytes());
            let numbers = one_by_one(numbers);
            let inverse = scales.inverses[i];
            for i in 0..BLOCK {
                block[2 + i] = low_byte((numbers[i] * inverse).round());
            }
        }
    }
    Ok(())
}

#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn encode_q4(numbers: &[[f32; BLOCK]], data: &mut [[u8; 18]]) -> Result<(), RangeError> {
    for (data, numbers) in data.chunks_mut(GROUP).zip(numbers.chunks(GROUP)) {
        let mut scales = Scales::NONE;
        for (scale, numbers) in scales.exact.iter_mut().zip(numbers) {
            let numbers = one_by_one(numbers);
            // The bits of positive numbers, and of negative ones without their sign, are in
            // the order of their sizes.
            let (mut above, mut below) = (0, 0);
            for number in numbers {
                let bits = number.to_bits() as i32;
                above = above.max(bits);
                below = below.max(bits & ABS as i32 & (bits >> 31));
            }
            let sign = u32::from(above < below) << 31;
            let mut furthest = f32::from_bits(above.max(below) as u32 | sign);
            if above == below {
                // The sign is that of the first of the numbers that are this far from zero.
                let first = numbers.iter().find(|number| number.abs() == furthest);
                furthest = first.copied().unwrap_or(furthest);
            }
            *scale = furthest / -8.0;
        }
        scales.finish(numbers.len())?;
        for (i, (block, numbers)) in data.iter_mut().zip(numbers).enumerate() {
            block[..2].copy_from_slice(&scales.halves[i].to_le_bytes());
            let numbers = one_by_one(numbers);
            let inverse = scales.inverses[i];
            let mut codes = [0u8; BLOCK];
            for i in 0..BLOCK {
                let code = numbers[i] * inverse + 8.5;
                let code = if code < 15.0 { code } else { 15.0 };
                codes[i] = low_byte(code.trunc());
            }
            let (low, high) = codes.split_at(BLOCK / 2);
            let mut pairs = [0u8; BLOCK / 2];
            for i in 0..BLOCK / 2 {
                pairs[i] = low[i] | high[i] << 4;
            }
            block[2..].copy_from_slice(&pairs);
        }
    }
    Ok(())
}

/// Whether the scales of all blocks are finite.
pub fn scales_are_finite<const N: usize>(blocks: &[[u8; N]]) -> bool {
    let mut bad = false;
    for block in blocks {
        bad |= block[1] & 0x7C == 0x7C;
    }
    !bad
}

/// What the numbers of a tensor have been so far.
#[derive(Debug, Clone, Copy)]
pub struct Statistics {
    pub smallest: f64,
    pub largest: f64,
    pub sum: f64,
    pub finite: u64,
    pub zeros: u64,
}

impl Default for Statistics {
    fn default() -> Self {
        Statistics {
            smallest: f64::INFINITY,
            largest: f64::NEG_INFINITY,
            sum: 0.0,
            finite: 0,
            zeros: 0,
        }
    }
}

impl Statistics {
    /// Adds numbers one after the other.
    fn add_slowly(&mut self, numbers: &[f32]) {
        for &number in numbers.iter().filter(|number| number.is_finite()) {
            let number = f64::from(number);
            self.finite += 1;
            self.zeros += u64::from(number == 0.0);
            self.smallest = self.smallest.min(number);
            self.largest = self.largest.max(number);
            self.sum += number;
        }
    }

    pub fn add(&mut self, numbers: &[f32]) {
        let (groups, rest) = numbers.as_chunks::<LANES>();
        match summarize(groups) {
            Some(part) => {
                // When every number and the sum so far are multiples of 2^-24 and stay
                // small, no addition rounds, and the order does not matter.
                let size = part.largest.max(-part.smallest).max(0.0) * part.finite as f64;
                let is_exact = part.is_on_grid
                    && self.sum.abs() + size <= EXACT
                    && (self.sum * f64::from(GRID)).fract() == 0.0;
                self.finite += part.finite;
                self.zeros += part.zeros;
                self.smallest = self.smallest.min(part.smallest);
                self.largest = self.largest.max(part.largest);
                if is_exact {
                    self.sum += part.sum;
                } else {
                    for &number in groups.as_flattened() {
                        self.sum += f64::from(number);
                    }
                }
            }
            None => self.add_slowly(groups.as_flattened()),
        }
        self.add_slowly(rest);
    }
}

struct Summary {
    smallest: f64,
    largest: f64,
    sum: f64,
    finite: u64,
    zeros: u64,
    is_on_grid: bool,
}

/// The statistics of numbers in any order, or none if one is not finite.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
fn summarize(groups: &[[f32; LANES]]) -> Option<Summary> {
    let mut smallest = [f32::INFINITY; LANES];
    let mut largest = [f32::NEG_INFINITY; LANES];
    let mut sums = [0f64; LANES];
    let mut zeros = [0u32; LANES];
    let mut off_grid = [0u32; LANES];
    for group in groups {
        for i in 0..LANES {
            let number = group[i];
            smallest[i] = if number < smallest[i] {
                number
            } else {
                smallest[i]
            };
            largest[i] = if number > largest[i] {
                number
            } else {
                largest[i]
            };
            zeros[i] += u32::from(number == 0.0);
            let steps = number * GRID;
            off_grid[i] |= u32::from(steps.trunc() != steps);
        }
        for i in 0..LANES {
            sums[i] += f64::from(group[i]);
        }
    }
    // One number that is not finite spoils the sum, and nothing else can.
    let sum: f64 = sums.iter().sum();
    if !sum.is_finite() {
        return None;
    }
    let smallest = smallest.into_iter().fold(f32::INFINITY, f32::min);
    let largest = largest.into_iter().fold(f32::NEG_INFINITY, f32::max);
    Some(Summary {
        smallest: smallest.into(),
        largest: largest.into(),
        sum,
        finite: (groups.len() * LANES) as u64,
        zeros: zeros.iter().map(|&count| u64::from(count)).sum(),
        is_on_grid: off_grid.iter().all(|&off| off == 0),
    })
}

/// How far numbers are from their references.
#[derive(Debug, Clone, Copy, Default)]
pub struct Distance {
    pub pairs: u64,
    pub squares: f64,
    pub signal: f64,
    pub worst: f64,
}

impl Distance {
    pub fn merge(&mut self, other: &Distance) {
        self.pairs += other.pairs;
        self.squares += other.squares;
        self.signal += other.signal;
        self.worst = self.worst.max(other.worst);
    }

    pub fn add(&mut self, numbers: &[f32], references: &[f32]) {
        let (groups, rest) = numbers.as_chunks::<LANES>();
        let (others, other_rest) = references.as_chunks::<LANES>();
        match measure(groups, others) {
            Some(part) => self.merge(&part),
            None => self.add_slowly(groups.as_flattened(), others.as_flattened()),
        }
        self.add_slowly(rest, other_rest);
    }

    fn add_slowly(&mut self, numbers: &[f32], references: &[f32]) {
        for (&number, &reference) in numbers.iter().zip(references) {
            if !(number.is_finite() && reference.is_finite()) {
                continue;
            }
            let reference = f64::from(reference);
            let distance = f64::from(number) - reference;
            self.pairs += 1;
            self.squares += distance * distance;
            self.signal += reference * reference;
            self.worst = self.worst.max(distance.abs());
        }
    }
}

/// The distances of numbers, or none if one is not finite.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
fn measure(groups: &[[f32; LANES]], others: &[[f32; LANES]]) -> Option<Distance> {
    let mut squares = [0f64; LANES];
    let mut signal = [0f64; LANES];
    let mut worst = [0f64; LANES];
    for (numbers, references) in groups.iter().zip(others) {
        for i in 0..LANES {
            let reference = f64::from(references[i]);
            let distance = f64::from(numbers[i]) - reference;
            squares[i] += distance * distance;
            signal[i] += reference * reference;
            let distance = distance.abs();
            worst[i] = if distance > worst[i] {
                distance
            } else {
                worst[i]
            };
        }
    }
    // One number that is not finite spoils the sums.
    let squares: f64 = squares.iter().sum();
    let signal: f64 = signal.iter().sum();
    if !(squares.is_finite() && signal.is_finite()) {
        return None;
    }
    Some(Distance {
        pairs: (groups.len().min(others.len()) * LANES) as u64,
        squares,
        signal,
        worst: worst.into_iter().fold(0.0, f64::max),
    })
}

/// The pairs of numbers that differ.
#[derive(Debug, Clone, Copy, Default)]
pub struct Differences {
    pub count: u64,
    pub worst: f64,
}

impl Differences {
    pub fn add(&mut self, first: &[f32], second: &[f32], within: f64) {
        let (groups, rest) = first.as_chunks::<LANES>();
        let (others, other_rest) = second.as_chunks::<LANES>();
        match compare(groups, others, within) {
            Some(part) => {
                self.count += part.count;
                self.worst = self.worst.max(part.worst);
            }
            None => self.add_slowly(groups.as_flattened(), others.as_flattened(), within),
        }
        self.add_slowly(rest, other_rest, within);
    }

    fn add_slowly(&mut self, first: &[f32], second: &[f32], within: f64) {
        for (&a, &b) in first.iter().zip(second) {
            if a.to_bits() == b.to_bits() {
                continue;
            }
            if a.is_finite() && b.is_finite() {
                let distance = (f64::from(a) - f64::from(b)).abs();
                self.worst = self.worst.max(distance);
                self.count += u64::from(distance > within);
            } else {
                self.count += u64::from(!(a.is_nan() && b.is_nan()));
            }
        }
    }
}

/// The differences of numbers, or none if one is not finite.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
fn compare(groups: &[[f32; LANES]], others: &[[f32; LANES]], within: f64) -> Option<Differences> {
    let mut finite = [true; LANES];
    let mut count = [0u64; LANES];
    let mut worst = [0f64; LANES];
    for (first, second) in groups.iter().zip(others) {
        for i in 0..LANES {
            let distance = (f64::from(first[i]) - f64::from(second[i])).abs();
            finite[i] &= distance < f64::INFINITY;
            worst[i] = if distance > worst[i] {
                distance
            } else {
                worst[i]
            };
            count[i] += u64::from(distance > within);
        }
    }
    if finite.contains(&false) {
        return None;
    }
    Some(Differences {
        count: count.iter().sum(),
        worst: worst.into_iter().fold(0.0, f64::max),
    })
}

/// The modulus of the generator MINSTD, 2^31 - 1.
const MODULUS: u64 = 2_147_483_647;

const fn powers() -> [u64; BLOCK + 2] {
    let mut powers = [1; BLOCK + 2];
    let mut i = 1;
    while i < powers.len() {
        powers[i] = powers[i - 1] * 48271 % MODULUS;
        i += 1;
    }
    powers
}

/// What a state is multiplied with to go this many draws on.
const POWERS: [u64; BLOCK + 2] = powers();

/// Fills whole runs of numbers from the generator, each run with a spread of its own.
#[multiversion(targets(
    "x86_64+avx512f+avx512bw+avx512cd+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt",
    "x86_64+sse4.2"
))]
pub fn fill_random(state: &mut u64, runs: &mut [[f32; BLOCK]]) {
    /// The rest for a product of two numbers below the modulus.
    #[inline(always)]
    fn reduce(product: u64) -> u64 {
        let sum = (product & MODULUS) + (product >> 31);
        if sum >= MODULUS {
            sum - MODULUS
        } else {
            sum
        }
    }
    for run in runs {
        // The state before the run, below 2^31, so that each product has 62 bits.
        let start = *state & 0xFFFF_FFFF;
        let spread = 1 + (reduce(start * POWERS[1]) % 40) as i32;
        let mut draws = [0i32; BLOCK];
        for i in 0..BLOCK {
            draws[i] = reduce(start * POWERS[i + 2]) as i32;
        }
        for i in 0..BLOCK {
            let r = draws[i];
            let noise = (r & 1023) + (r >> 10 & 1023) + (r >> 20 & 1023) - 1534;
            run[i] = (noise * spread) as f32 * (1.0 / 262_144.0);
        }
        *state = reduce(start * POWERS[BLOCK + 1]);
    }
}

/// Rows of numbers in a buffer whose rows are `width` apart.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub width: usize,
    pub rows: usize,
    pub columns: usize,
}

/// Copies numbers that are `down` apart from row to row and `across` from column to
/// column, in tiles so that a cache line of the source is used in one go.
pub fn gather(source: &[Bytes4], (down, across): (usize, usize), numbers: &mut [f32], grid: Grid) {
    const TILE: usize = 16;
    for left in (0..grid.columns).step_by(TILE) {
        let right = grid.columns.min(left + TILE);
        for top in (0..grid.rows).step_by(TILE) {
            for row in top..grid.rows.min(top + TILE) {
                let line = &mut numbers[row * grid.width + left..][..right - left];
                let values = source[row * down + left * across..].iter().step_by(across);
                for (number, value) in line.iter_mut().zip(values) {
                    *number = f32::from_le_bytes(*value);
                }
            }
        }
    }
}
