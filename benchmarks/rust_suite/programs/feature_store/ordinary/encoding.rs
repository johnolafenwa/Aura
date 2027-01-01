//! How the values of a chunk become bytes.

use crate::binary::{self, Input};
use crate::error::{Error, Result};
use crate::value::LIMIT;
use std::collections::HashMap;

pub const PLAIN: u8 = 0;
pub const DELTA: u8 = 1;
pub const PACKED: u8 = 2;
pub const TEXTS: u8 = 3;
pub const WORDS: u8 = 4;
const WIDEST: u32 = 62;

/// The number of bits of the largest packed number.
fn width_of(largest: u64) -> u32 {
    64 - largest.leading_zeros()
}

fn packed_size(count: usize, width: u32) -> usize {
    (count * width as usize).div_ceil(8)
}

fn write_packed(out: &mut Vec<u8>, width: u32, numbers: impl Iterator<Item = u64>) {
    let (mut buffer, mut bits) = (0u128, 0);
    for number in numbers {
        buffer |= u128::from(number) << bits;
        bits += width;
        while bits >= 8 {
            out.push(buffer as u8);
            buffer >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push(buffer as u8);
    }
}

fn read_packed(input: &mut Input, count: usize) -> Result<Vec<u64>> {
    let width = u32::from(input.byte()?);
    if width > WIDEST {
        return Err(Error::Corrupt);
    }
    let mut bytes = input.take(packed_size(count, width))?.iter();
    let mask = (1u128 << width) - 1;
    let (mut buffer, mut bits) = (0u128, 0);
    let mut numbers = Vec::with_capacity(count);
    for _ in 0..count {
        while bits < width {
            let byte = bytes.next().ok_or(Error::Corrupt)?;
            buffer |= u128::from(*byte) << bits;
            bits += 8;
        }
        numbers.push((buffer & mask) as u64);
        buffer >>= width;
        bits -= width;
    }
    // The bits that are left over are 0.
    if buffer != 0 {
        return Err(Error::Corrupt);
    }
    Ok(numbers)
}

fn differences(numbers: &[i64]) -> impl Iterator<Item = i64> + '_ {
    numbers.windows(2).map(|pair| pair[1] - pair[0])
}

/// Writes numbers in the smallest encoding and gives its code.
pub fn write_numbers(out: &mut Vec<u8>, numbers: &[i64]) -> u8 {
    let (Some(&least), Some(&largest)) = (numbers.iter().min(), numbers.iter().max()) else {
        return PLAIN;
    };
    let size = |number| binary::varint_size(binary::zigzag(number));
    let width = width_of((largest - least) as u64);
    let plain: usize = numbers.iter().map(|&number| size(number)).sum();
    let delta = size(numbers[0]) + differences(numbers).map(size).sum::<usize>();
    let packed = size(least) + 1 + packed_size(numbers.len(), width);

    if plain <= delta && plain <= packed {
        for &number in numbers {
            binary::write_zigzag(out, number);
        }
        PLAIN
    } else if delta <= packed {
        binary::write_zigzag(out, numbers[0]);
        for difference in differences(numbers) {
            binary::write_zigzag(out, difference);
        }
        DELTA
    } else {
        binary::write_zigzag(out, least);
        out.push(width as u8);
        let offsets = numbers.iter().map(|&number| (number - least) as u64);
        write_packed(out, width, offsets);
        PACKED
    }
}

/// Writes texts in the smaller encoding and gives its code.
pub fn write_texts(out: &mut Vec<u8>, texts: &[&str]) -> u8 {
    let mut places = HashMap::new();
    let mut words = Vec::new();
    let codes: Vec<u64> = texts
        .iter()
        .map(|&text| {
            *places.entry(text).or_insert_with(|| {
                words.push(text);
                words.len() as u64 - 1
            })
        })
        .collect();
    let size = |text: &&str| binary::varint_size(text.len() as u64) + text.len();
    let width = width_of((words.len() as u64).saturating_sub(1));
    let plain: usize = texts.iter().map(size).sum();
    let packed = binary::varint_size(words.len() as u64)
        + words.iter().map(size).sum::<usize>()
        + 1
        + packed_size(texts.len(), width);

    if texts.is_empty() || plain <= packed {
        for text in texts {
            binary::write_string(out, text);
        }
        return TEXTS;
    }
    binary::write_varint(out, words.len() as u64);
    for word in words {
        binary::write_string(out, word);
    }
    out.push(width as u8);
    write_packed(out, width, codes.into_iter());
    WORDS
}

fn checked(number: Option<i64>) -> Result<i64> {
    number
        .filter(|number| number.unsigned_abs() <= LIMIT.unsigned_abs())
        .ok_or(Error::Corrupt)
}

/// Whether an encoding is one for texts, or nothing when there is no such encoding.
pub fn is_for_texts(encoding: u8) -> Option<bool> {
    match encoding {
        PLAIN | DELTA | PACKED => Some(false),
        TEXTS | WORDS => Some(true),
        _ => None,
    }
}

pub fn read_numbers(input: &mut Input, encoding: u8, count: usize) -> Result<Vec<i64>> {
    match encoding {
        PLAIN => (0..count).map(|_| checked(Some(input.zigzag()?))).collect(),
        DELTA => {
            let mut last = 0i64;
            let mut numbers = Vec::with_capacity(count);
            for _ in 0..count {
                last = checked(last.checked_add(input.zigzag()?))?;
                numbers.push(last);
            }
            Ok(numbers)
        }
        PACKED => {
            let least = checked(Some(input.zigzag()?))?;
            read_packed(input, count)?
                .into_iter()
                .map(|offset| checked(least.checked_add_unsigned(offset)))
                .collect()
        }
        _ => Err(Error::Corrupt),
    }
}

pub fn read_texts(input: &mut Input, encoding: u8, count: usize) -> Result<Vec<String>> {
    match encoding {
        TEXTS => (0..count)
            .map(|_| input.string().map(str::to_string))
            .collect(),
        WORDS => {
            let different = input.count()?;
            if different > count {
                return Err(Error::Corrupt);
            }
            let words = (0..different)
                .map(|_| input.string())
                .collect::<Result<Vec<_>>>()?;
            read_packed(input, count)?
                .into_iter()
                .map(|place| match words.get(place as usize) {
                    Some(word) => Ok(word.to_string()),
                    None => Err(Error::Corrupt),
                })
                .collect()
        }
        _ => Err(Error::Corrupt),
    }
}
