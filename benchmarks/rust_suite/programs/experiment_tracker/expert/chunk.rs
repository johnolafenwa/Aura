//! Chunks: the compressed form of up to 4,096 points.
//!
//! An encoder keeps its columns from one chunk to the next, and finds the size of each encoding
//! from the largest number of each block before it writes the best one.

use crate::bytes::{put_varint, put_zigzag, unzigzag, varint_length, zigzag, Reader};
use crate::error::{Fault, Result};
use crate::number::LIMIT;
use crate::points::{Points, NAN};
use crate::simd::{self, fast};

pub const CHUNK_POINTS: usize = 4096;

/// Chunks of a change with this many points are kept, so that a checkpoint can copy them.
pub const KEEP_BODY: usize = 64;

/// Numbers are packed in blocks of this many, each with its own width.
pub const BLOCK: usize = 64;

/// The inverses of the powers of five modulo 2^64.
const FIFTHS: [u64; 10] = {
    let mut inverses = [1u64; 10];
    let mut i = 1;
    while i < 10 {
        inverses[i] = inverses[i - 1].wrapping_mul(0xcccc_cccc_cccc_cccd);
        i += 1;
    }
    inverses
};

#[inline(always)]
fn width(block: &[u64]) -> usize {
    64 - simd::any_bits(block).leading_zeros() as usize
}

#[inline(always)]
fn packed_length(numbers: &[u64]) -> usize {
    let blocks = numbers.chunks(BLOCK);
    blocks
        .map(|block| 1 + (block.len() * width(block)).div_ceil(8))
        .sum()
}

#[inline(always)]
fn pack(out: &mut Vec<u8>, numbers: &[u64]) {
    for block in numbers.chunks(BLOCK) {
        let width = width(block);
        out.push(width as u8);
        if width == 0 {
            continue;
        }
        let mut bytes = [0u8; BLOCK * 8 + 8];
        let (mut word, mut held, mut at) = (0u64, 0, 0);
        for number in block {
            word |= number << held;
            held += width;
            if held >= 64 {
                bytes[at..at + 8].copy_from_slice(&word.to_le_bytes());
                at += 8;
                held -= 64;
                // The bits that did not fit, none when the number ended at the word.
                word = if held == 0 {
                    0
                } else {
                    number >> (width - held)
                };
            }
        }
        bytes[at..at + 8].copy_from_slice(&word.to_le_bytes());
        out.extend_from_slice(&bytes[..(block.len() * width).div_ceil(8)]);
    }
}

/// Reads packed numbers over those in `numbers`.
#[inline(always)]
fn unpack(reader: &mut Reader, count: usize, numbers: &mut Vec<u64>) -> Result<()> {
    numbers.resize(count, 0);
    for block in numbers.chunks_mut(BLOCK) {
        let width = usize::from(reader.byte()?);
        if width > 64 {
            return Err(Fault::Corrupt);
        }
        let packed = reader.take((block.len() * width).div_ceil(8))?;
        if width > 0 {
            let mut bytes = [0u8; BLOCK * 8 + 8];
            bytes[..packed.len()].copy_from_slice(packed);
            simd::unpack(&bytes, width, block);
        } else {
            block.fill(0);
        }
    }
    Ok(())
}

/// Writes chunks.
#[derive(Default)]
pub struct Encoder {
    gaps: Vec<u64>,
    /// The values that are not `nan`, divided by their power of ten.
    numbers: Vec<i64>,
    changes: Vec<u64>,
    turns: Vec<u64>,
    above: Vec<u64>,
}

impl Encoder {
    /// Adds the chunk of these points, 1 to 4,096 of them, to `out`.
    pub fn encode(&mut self, out: &mut Vec<u8>, steps: &[u64], values: &[i64]) {
        encode(self, out, steps, values);
    }

    #[inline(always)]
    fn encode_points(&mut self, out: &mut Vec<u8>, steps: &[u64], values: &[i64]) {
        put_varint(out, steps.len() as u64);
        put_varint(out, steps[0]);
        self.encode_gaps(out, steps);

        let nans = values.iter().filter(|value| **value == NAN).count();
        put_varint(out, nans as u64);
        self.numbers.clear();
        if nans == 0 {
            self.numbers.extend_from_slice(values);
        } else {
            let mut next = 0;
            for (i, _) in values.iter().enumerate().filter(|(_, v)| **v == NAN) {
                put_varint(out, (i - next) as u64);
                next = i + 1;
            }
            self.numbers.extend(values.iter().filter(|v| **v != NAN));
        }
        match self.numbers[..] {
            [] => {}
            // A single value has no differences, and its zigzag varint alone is the shortest.
            [value] => {
                let exponent = self.scale();
                out.extend_from_slice(&[exponent, 0]);
                put_zigzag(out, value / 10i64.pow(exponent.into()));
            }
            _ => self.encode_values(out),
        }
    }

    #[inline(always)]
    fn encode_gaps(&mut self, out: &mut Vec<u8>, steps: &[u64]) {
        let count = steps.len() - 1;
        let gap = if count > 0 { steps[1] - steps[0] } else { 0 };
        if simd::is_even(steps, gap) {
            out.push(0);
            put_varint(out, gap);
        } else {
            self.gaps.clear();
            self.gaps
                .extend(steps.windows(2).map(|pair| pair[1] - pair[0]));
            out.push(1);
            pack(out, &self.gaps);
        }
    }

    /// Divides the numbers by the largest power of ten, up to 9, that divides them all.
    #[inline(always)]
    fn scale(&mut self) -> u8 {
        let Some(first) = self.numbers.first() else {
            return 0;
        };
        // No more than what divides the first one.
        let mut exponent = 9;
        while first % 10i64.pow(exponent as u32) != 0 {
            exponent -= 1;
        }
        let bits = simd::any_bits_signed(&self.numbers);
        exponent = exponent.min(bits.trailing_zeros() as usize);
        while exponent > 0 {
            let largest = u64::MAX / 5u64.pow(exponent as u32);
            if simd::divides(&self.numbers, FIFTHS[exponent], largest) {
                break;
            }
            exponent -= 1;
        }
        if exponent > 0 {
            simd::divide(&mut self.numbers, FIFTHS[exponent], exponent as u32);
        }
        exponent as u8
    }

    #[inline(always)]
    fn encode_values(&mut self, out: &mut Vec<u8>) {
        let exponent = self.scale();
        let numbers = &self.numbers[..];
        let first = numbers[0];
        let (min, _) = simd::limits(numbers);
        self.changes.resize(numbers.len() - 1, 0);
        self.turns.resize(numbers.len() - 1, 0);
        self.above.resize(numbers.len(), 0);
        let changed = simd::differences(numbers, &mut self.changes, &mut self.turns);
        simd::above(numbers, min, &mut self.above);

        let runs = || {
            numbers
                .chunk_by(|a, b| a == b)
                .map(|run| (run.len() as u64, run[0]))
        };
        let first_length = varint_length(zigzag(first));
        let by_change = first_length + packed_length(&self.changes);
        let by_turn = first_length + packed_length(&self.turns);
        let by_above = varint_length(zigzag(min)) + packed_length(&self.above);
        // A run takes two bytes or more, which often is too much already.
        let by_run = if 2 * (changed + 1) > by_change.min(by_turn).min(by_above) {
            usize::MAX
        } else {
            runs()
                .map(|(n, v)| varint_length(n) + varint_length(zigzag(v)))
                .sum()
        };
        let lengths = [by_change, by_turn, by_run, by_above];
        let code = (0..4).min_by_key(|code| lengths[*code]).unwrap_or(0);
        out.extend_from_slice(&[exponent, code as u8]);
        match code {
            0 => {
                put_zigzag(out, first);
                pack(out, &self.changes);
            }
            1 => {
                put_zigzag(out, first);
                pack(out, &self.turns);
            }
            2 => {
                for (length, value) in runs() {
                    put_varint(out, length);
                    put_zigzag(out, value);
                }
            }
            _ => {
                put_zigzag(out, min);
                pack(out, &self.above);
            }
        }
    }
}

fast! {
    fn encode(encoder: &mut Encoder, out: &mut Vec<u8>, steps: &[u64], values: &[i64]) {
        encoder.encode_points(out, steps, values);
    }
}

fast! {
    fn decode_points(
        reader: &mut Reader,
        points: &mut Points,
        with_nans: bool,
        packed: &mut Vec<u64>,
    ) -> Result<()> {
        read(reader, points, with_nans, packed)
    }
}

/// Reads a chunk, checks that its points could be written like that, and adds them to `points`.
/// Without `with_nans` the points that are `nan` are left out.
pub fn decode(
    reader: &mut Reader,
    points: &mut Points,
    with_nans: bool,
    packed: &mut Vec<u64>,
) -> Result<()> {
    decode_points(reader, points, with_nans, packed)
}

#[inline(always)]
fn read(
    reader: &mut Reader,
    points: &mut Points,
    with_nans: bool,
    packed: &mut Vec<u64>,
) -> Result<()> {
    let size = reader.size()?;
    if !(1..=CHUNK_POINTS).contains(&size) {
        return Err(Fault::Corrupt);
    }
    let start = points.steps.len();
    decode_steps(reader, size, &mut points.steps, packed)?;
    let nans = reader.size()?;
    if nans > size {
        return Err(Fault::Corrupt);
    }
    if nans == 0 {
        return decode_values(reader, size, &mut points.values, packed);
    }
    let mut positions = Vec::with_capacity(nans);
    let mut next = 0;
    for _ in 0..nans {
        let position = next + reader.size()?.min(size);
        if position >= size {
            return Err(Fault::Corrupt);
        }
        positions.push(position);
        next = position + 1;
    }
    let mut good = Vec::new();
    if nans < size {
        decode_values(reader, size - nans, &mut good, packed)?;
    }
    if with_nans {
        let mut rest = &good[..];
        for position in positions {
            let (part, after) = rest.split_at(position - (points.values.len() - start));
            points.values.extend_from_slice(part);
            points.values.push(NAN);
            rest = after;
        }
        points.values.extend_from_slice(rest);
    } else {
        points.values.extend_from_slice(&good);
        let mut nans = positions.into_iter().peekable();
        let mut kept = start;
        for i in 0..size {
            if nans.next_if_eq(&i).is_none() {
                points.steps[kept] = points.steps[start + i];
                kept += 1;
            }
        }
        points.steps.truncate(kept);
    }
    Ok(())
}

#[inline(always)]
fn decode_steps(
    reader: &mut Reader,
    size: usize,
    steps: &mut Vec<u64>,
    packed: &mut Vec<u64>,
) -> Result<()> {
    let first = reader.varint()?;
    let kind = reader.byte()?;
    if kind == 0 {
        let gap = reader.varint()?;
        let last = gap
            .checked_mul(size as u64 - 1)
            .and_then(|whole| first.checked_add(whole));
        if last.is_none_or(|last| last > LIMIT) || gap == 0 && size > 1 {
            return Err(Fault::Corrupt);
        }
        steps.extend((0..size as u64).map(|i| first + gap * i));
        return Ok(());
    }
    if kind != 1 {
        return Err(Fault::Corrupt);
    }
    unpack(reader, size - 1, packed)?;
    let mut step = first;
    steps.push(step);
    for gap in packed.iter() {
        if *gap == 0 || *gap > LIMIT || step > LIMIT {
            return Err(Fault::Corrupt);
        }
        step += gap;
        steps.push(step);
    }
    if step > LIMIT {
        return Err(Fault::Corrupt);
    }
    Ok(())
}

#[inline(always)]
fn decode_values(
    reader: &mut Reader,
    size: usize,
    values: &mut Vec<i64>,
    packed: &mut Vec<u64>,
) -> Result<()> {
    let start = values.len();
    let exponent = reader.byte()?;
    let code = reader.byte()?;
    if exponent > 9 {
        return Err(Fault::Corrupt);
    }
    match code {
        0 | 1 => {
            let mut value = reader.zigzag()?;
            unpack(reader, size - 1, packed)?;
            values.reserve(size);
            values.push(value);
            if code == 0 {
                values.extend(packed.iter().map(|number| {
                    value = value.wrapping_add(unzigzag(*number));
                    value
                }));
            } else {
                let mut change = 0i64;
                values.extend(packed.iter().map(|number| {
                    change = change.wrapping_add(unzigzag(*number));
                    value = value.wrapping_add(change);
                    value
                }));
            }
        }
        2 => {
            let mut left = size;
            while left > 0 {
                let length = reader.size()?;
                let value = reader.zigzag()?;
                if length == 0 || length > left {
                    return Err(Fault::Corrupt);
                }
                values.extend(std::iter::repeat_n(value, length));
                left -= length;
            }
        }
        3 => {
            let min = reader.zigzag()?;
            unpack(reader, size, packed)?;
            let largest = LIMIT as i64 / 10i64.pow(exponent.into());
            if min < -largest || simd::any_bits(packed) > i64::MAX as u64 {
                return Err(Fault::Corrupt);
            }
            values.extend(packed.iter().map(|number| min.wrapping_add(*number as i64)));
        }
        _ => return Err(Fault::Corrupt),
    }
    // A sum that wraps around is never back within the limit, so this finds those too.
    let scale = 10i64.pow(exponent.into());
    let largest = LIMIT as i64 / scale;
    let values = &mut values[start..];
    let (min, max) = simd::limits(values);
    if min < -largest || max > largest {
        return Err(Fault::Corrupt);
    }
    if exponent > 0 {
        simd::multiply(values, scale);
    }
    Ok(())
}
