//! Chunks: the compressed form of up to 4,096 points.

use crate::bytes::{put_varint, put_zigzag, unzigzag, varint_length, zigzag, Reader};
use crate::error::{Fault, Result};
use crate::number::LIMIT;
use crate::points::{Points, NAN};

pub const CHUNK_POINTS: usize = 4096;

/// Numbers are packed in blocks of this many, each with its own width.
const BLOCK: usize = 64;

fn width(block: &[u64]) -> u32 {
    64 - block.iter().fold(0, |all, n| all | n).leading_zeros()
}

fn block_bytes(count: usize, width: u32) -> usize {
    (count * width as usize).div_ceil(8)
}

fn packed_length(numbers: &[u64]) -> usize {
    let blocks = numbers.chunks(BLOCK);
    blocks
        .map(|block| 1 + block_bytes(block.len(), width(block)))
        .sum()
}

fn pack(out: &mut Vec<u8>, numbers: &[u64]) {
    for block in numbers.chunks(BLOCK) {
        let width = width(block);
        out.push(width as u8);
        let end = out.len() + block_bytes(block.len(), width);
        let (mut bits, mut held) = (0u128, 0);
        for number in block {
            bits |= u128::from(*number) << held;
            held += width;
            if held >= 64 {
                out.extend_from_slice(&(bits as u64).to_le_bytes());
                bits >>= 64;
                held -= 64;
            }
        }
        out.extend_from_slice(&(bits as u64).to_le_bytes()[..end - out.len()]);
    }
}

fn unpack(reader: &mut Reader, count: usize) -> Result<Vec<u64>> {
    let mut numbers = Vec::with_capacity(count);
    while numbers.len() < count {
        let size = BLOCK.min(count - numbers.len());
        let width = u32::from(reader.byte()?);
        if width > 64 {
            return Err(Fault::Corrupt);
        }
        let mut words = reader.take(block_bytes(size, width))?.chunks(8);
        let mask = if width == 64 {
            u64::MAX
        } else {
            (1 << width) - 1
        };
        let (mut bits, mut held) = (0u128, 0);
        for _ in 0..size {
            if held < width {
                let mut word = [0; 8];
                if let Some(bytes) = words.next() {
                    word[..bytes.len()].copy_from_slice(bytes);
                }
                bits |= u128::from(u64::from_le_bytes(word)) << held;
                held += 64;
            }
            numbers.push(bits as u64 & mask);
            bits >>= width;
            held -= width;
        }
    }
    Ok(numbers)
}

/// Adds the chunk of these points, 1 to 4,096 of them, to `out`.
pub fn encode(out: &mut Vec<u8>, steps: &[u64], values: &[i64]) {
    put_varint(out, steps.len() as u64);
    put_varint(out, steps[0]);
    let gaps: Vec<u64> = steps.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let gap = gaps.first().copied().unwrap_or(0);
    if gaps.iter().all(|other| *other == gap) {
        out.push(0);
        put_varint(out, gap);
    } else {
        out.push(1);
        pack(out, &gaps);
    }

    let nans = values.iter().filter(|value| **value == NAN).count();
    put_varint(out, nans as u64);
    let mut next = 0;
    for (i, _) in values.iter().enumerate().filter(|(_, v)| **v == NAN) {
        put_varint(out, (i - next) as u64);
        next = i + 1;
    }
    if nans < values.len() {
        let good: Vec<i64> = values.iter().copied().filter(|v| *v != NAN).collect();
        encode_values(out, &good);
    }
}

/// The largest exponent up to 9 whose power of ten divides all values.
fn common_exponent(values: &[i64]) -> u32 {
    let mut exponent = 9;
    let mut scale = 10i64.pow(exponent);
    for value in values {
        while value % scale != 0 {
            exponent -= 1;
            scale /= 10;
        }
    }
    exponent
}

fn encode_values(out: &mut Vec<u8>, units: &[i64]) {
    let exponent = common_exponent(units);
    let scale = 10i64.pow(exponent);
    let values: Vec<i64> = units.iter().map(|v| v / scale).collect();

    let first = values[0];
    let changes: Vec<i64> = values.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let before = std::iter::once(&0).chain(&changes);
    let second: Vec<u64> = changes
        .iter()
        .zip(before)
        .map(|(a, b)| zigzag(a - b))
        .collect();
    let changes: Vec<u64> = changes.into_iter().map(zigzag).collect();
    let min = values.iter().copied().min().unwrap_or(first);
    let above: Vec<u64> = values.iter().map(|v| (v - min) as u64).collect();
    let runs = || {
        values
            .chunk_by(|a, b| a == b)
            .map(|run| (run.len() as u64, run[0]))
    };

    let first_length = varint_length(zigzag(first));
    let lengths = [
        first_length + packed_length(&changes),
        first_length + packed_length(&second),
        runs()
            .map(|(n, v)| varint_length(n) + varint_length(zigzag(v)))
            .sum(),
        varint_length(zigzag(min)) + packed_length(&above),
    ];
    let code = (0..4).min_by_key(|code| lengths[*code]).unwrap_or(0);
    out.push(exponent as u8);
    out.push(code as u8);
    match code {
        0 => {
            put_zigzag(out, first);
            pack(out, &changes);
        }
        1 => {
            put_zigzag(out, first);
            pack(out, &second);
        }
        2 => {
            for (length, value) in runs() {
                put_varint(out, length);
                put_zigzag(out, value);
            }
        }
        _ => {
            put_zigzag(out, min);
            pack(out, &above);
        }
    }
}

/// Reads a chunk and checks that its points could be written like that.
pub fn decode(reader: &mut Reader) -> Result<Points> {
    let size = reader.size()?;
    if !(1..=CHUNK_POINTS).contains(&size) {
        return Err(Fault::Corrupt);
    }
    let steps = decode_steps(reader, size)?;
    let nans = reader.size()?;
    if nans > size {
        return Err(Fault::Corrupt);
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
    if nans == size {
        return Ok(Points {
            steps,
            values: vec![NAN; size],
        });
    }
    let good = decode_values(reader, size - nans)?;
    if nans == 0 {
        return Ok(Points {
            steps,
            values: good,
        });
    }
    let mut values = Vec::with_capacity(size);
    let mut rest = &good[..];
    for position in positions {
        let (part, after) = rest.split_at(position - values.len());
        values.extend_from_slice(part);
        values.push(NAN);
        rest = after;
    }
    values.extend_from_slice(rest);
    Ok(Points { steps, values })
}

fn decode_steps(reader: &mut Reader, size: usize) -> Result<Vec<u64>> {
    let first = reader.varint()?;
    let gaps = match reader.byte()? {
        0 => vec![reader.varint()?; size - 1],
        1 => unpack(reader, size - 1)?,
        _ => return Err(Fault::Corrupt),
    };
    let mut steps = Vec::with_capacity(size);
    let mut step = first;
    steps.push(step);
    for gap in gaps {
        step = step.checked_add(gap).ok_or(Fault::Corrupt)?;
        if gap == 0 {
            return Err(Fault::Corrupt);
        }
        steps.push(step);
    }
    if step > LIMIT {
        return Err(Fault::Corrupt);
    }
    Ok(steps)
}

fn decode_values(reader: &mut Reader, size: usize) -> Result<Vec<i64>> {
    let exponent = reader.byte()?;
    if exponent > 9 {
        return Err(Fault::Corrupt);
    }
    let scale = 10i64.pow(exponent.into());
    let largest = LIMIT as i64 / scale;
    let code = reader.byte()?;
    let mut values = Vec::with_capacity(size);
    // A sum that wraps around is never back within the limit, so this finds those too.
    let mut push = |value: i64| {
        if value < -largest || value > largest {
            return Err(Fault::Corrupt);
        }
        values.push(value * scale);
        Ok(())
    };
    match code {
        0 | 1 => {
            let mut value = reader.zigzag()?;
            push(value)?;
            let mut change = 0i64;
            for number in unpack(reader, size - 1)? {
                let number = unzigzag(number);
                change = if code == 0 {
                    number
                } else {
                    change.wrapping_add(number)
                };
                value = value.wrapping_add(change);
                push(value)?;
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
                for _ in 0..length {
                    push(value)?;
                }
                left -= length;
            }
        }
        3 => {
            let min = reader.zigzag()?;
            push(min)?;
            values.clear();
            for number in unpack(reader, size)? {
                let value = min.checked_add_unsigned(number).ok_or(Fault::Corrupt)?;
                if value > largest {
                    return Err(Fault::Corrupt);
                }
                values.push(value * scale);
            }
        }
        _ => return Err(Fault::Corrupt),
    }
    Ok(values)
}
