//! Encodes the values of one chunk that are not null, and decodes them.

use crate::bytes::{
    bit_width, pack, packed_len, put_text, put_varint, unpack, unzigzag, varint_len, zigzag,
    ByteReader,
};
use crate::error::{Error, Result};
use crate::hash::TextNumbers;
use crate::simd::simd_fn;

pub const PLAIN: u8 = 0;
pub const RUNS: u8 = 1;
pub const PACKED: u8 = 2;
pub const DELTAS: u8 = 3;
pub const BITS: u8 = 4;
pub const DICTIONARY: u8 = 5;
pub const TEXT: u8 = 6;

/// The ranges of some values and of the differences between neighbours.
struct Ranges {
    min: i64,
    max: i64,
    min_delta: i64,
    max_delta: i64,
    /// How many values differ from the one before.
    changes: u64,
}

simd_fn! {
    fn ranges(values: &[i64]) -> Ranges {
        let mut found = Ranges {
            min: values[0],
            max: values[0],
            min_delta: i64::MAX,
            max_delta: i64::MIN,
            changes: 0,
        };
        for (before, value) in values.iter().zip(&values[1..]) {
            let delta = value.wrapping_sub(*before);
            found.min = found.min.min(*value);
            found.max = found.max.max(*value);
            found.min_delta = found.min_delta.min(delta);
            found.max_delta = found.max_delta.max(delta);
            found.changes += u64::from(delta != 0);
        }
        found
    }
}

simd_fn! {
    /// The size of the runs, or something above `limit` if it is larger.
    fn runs_len(values: &[i64], limit: usize) -> usize {
        let mut length = 0;
        let mut start = 0;
        for index in 1..=values.len() {
            if index == values.len() || values[index] != values[start] {
                length += varint_len((index - start) as u64) + varint_len(zigzag(values[start]));
                start = index;
                if length > limit {
                    break;
                }
            }
        }
        length
    }
}

/// Encodes at least one integer in the smallest way. Gives the code and the
/// smallest and largest value.
pub fn encode_ints(values: &[i64], out: &mut Vec<u8>) -> (u8, i64, i64) {
    let count = values.len();
    let Ranges {
        min,
        max,
        min_delta,
        max_delta,
        changes,
    } = ranges(values);
    let width = bit_width(max.wrapping_sub(min) as u64);
    let delta_width = bit_width(max_delta.wrapping_sub(min_delta) as u64);

    let mut best = (8 * count, PLAIN);
    best = best.min((9 + packed_len(count, width), PACKED));
    if count >= 2 {
        best = best.min((17 + packed_len(count - 1, delta_width), DELTAS));
    }
    // Every run takes at least 2 bytes.
    if 2 * (changes as usize + 1) <= best.0 {
        best = best.min((runs_len(values, best.0), RUNS));
    }

    match best.1 {
        RUNS => {
            for run in values.chunk_by(|a, b| a == b) {
                put_varint(out, run.len() as u64);
                put_varint(out, zigzag(run[0]));
            }
        }
        PACKED => {
            out.extend_from_slice(&min.to_le_bytes());
            out.push(width as u8);
            pack(out, count, width, |index| {
                values[index].wrapping_sub(min) as u64
            });
        }
        DELTAS => {
            out.extend_from_slice(&values[0].to_le_bytes());
            out.extend_from_slice(&min_delta.to_le_bytes());
            out.push(delta_width as u8);
            pack(out, count - 1, delta_width, |index| {
                values[index + 1]
                    .wrapping_sub(values[index])
                    .wrapping_sub(min_delta) as u64
            });
        }
        _ => out.extend(values.iter().flat_map(|v| v.to_le_bytes())),
    }
    (best.1, min, max)
}

/// Decodes `count` integers and adds them to `out`.
pub fn decode_ints(
    code: u8,
    reader: &mut ByteReader,
    count: usize,
    out: &mut Vec<i64>,
) -> Result<()> {
    let start = out.len();
    match code {
        PLAIN => {
            let bytes = reader.take(8 * count)?.chunks_exact(8);
            out.extend(bytes.map(|v| i64::from_le_bytes(v.try_into().expect("8 bytes"))));
        }
        RUNS => {
            while out.len() - start < count {
                let length = reader.varint()?;
                let value = unzigzag(reader.varint()?);
                if length == 0 || length > (count - (out.len() - start)) as u64 {
                    return Err(Error::Corrupt);
                }
                out.resize(out.len() + length as usize, value);
            }
        }
        PACKED => {
            let min = reader.i64()?;
            let width = checked_width(reader)?;
            unpack(
                reader.take(packed_len(count, width))?,
                count,
                width,
                min,
                out,
            )?;
        }
        DELTAS if count >= 2 => {
            let first = reader.i64()?;
            let min = reader.i64()?;
            let width = checked_width(reader)?;
            out.push(first);
            unpack(
                reader.take(packed_len(count - 1, width))?,
                count - 1,
                width,
                min,
                out,
            )?;
            let mut value = first;
            for delta in &mut out[start + 1..] {
                value = value.wrapping_add(*delta);
                *delta = value;
            }
        }
        _ => return Err(Error::Corrupt),
    }
    Ok(())
}

fn checked_width(reader: &mut ByteReader) -> Result<u32> {
    let width = u32::from(reader.u8()?);
    if width <= 64 {
        Ok(width)
    } else {
        Err(Error::Corrupt)
    }
}

/// Encodes at least one text as a dictionary or one by one. Gives the code and
/// calls `range` with the smallest and largest text.
pub fn encode_texts<R>(
    values: &[&str],
    out: &mut Vec<u8>,
    range: impl FnOnce(&[u8], &[u8]) -> R,
) -> (u8, R) {
    let text_len = |value: &&str| varint_len(value.len() as u64) + value.len();
    let plain_len: usize = values.iter().map(text_len).sum();

    let mut numbers = TextNumbers::new();
    let indexes = numbers.number_all(values);
    let width = bit_width(numbers.len() as u64 - 1);
    let dictionary_len = 4 + numbers.entries().len() + packed_len(values.len(), width);

    let code = if dictionary_len < plain_len {
        out.reserve(dictionary_len + 8);
        out.extend_from_slice(&(numbers.len() as u32).to_le_bytes());
        out.extend_from_slice(numbers.entries());
        pack(out, indexes.len(), width, |index| u64::from(indexes[index]));
        DICTIONARY
    } else {
        out.reserve(plain_len);
        values
            .iter()
            .for_each(|value| put_text(out, value.as_bytes()));
        TEXT
    };

    let (mut min, mut max) = (values[0].as_bytes(), values[0].as_bytes());
    let (mut min_prefix, mut max_prefix) = (prefix(min), prefix(max));
    for text in numbers.texts() {
        let start = prefix(text);
        if start <= min_prefix && text < min {
            (min, min_prefix) = (text, start);
        }
        if start >= max_prefix && text > max {
            (max, max_prefix) = (text, start);
        }
    }
    (code, range(min, max))
}

/// The first 8 bytes as an integer that orders like the text, except that it
/// does not tell apart some texts that agree in them.
#[inline(always)]
fn prefix(bytes: &[u8]) -> u64 {
    if let Some(first) = bytes.first_chunk() {
        return u64::from_be_bytes(*first);
    }
    bytes
        .iter()
        .fold(0, |all, byte| all << 8 | u64::from(*byte))
        << (8 * (7 - bytes.len()))
        << 8
}

/// Adds the texts of a chunk, and for a dictionary the entry of each value.
/// The entries of other chunks are numbered from 0, so these follow them.
pub fn decode_texts<'a>(
    code: u8,
    reader: &mut ByteReader<'a>,
    count: usize,
    texts: &mut Vec<&'a str>,
    picked: &mut Vec<u32>,
) -> Result<()> {
    let start = texts.len();
    let entries = match code {
        TEXT => count,
        DICTIONARY => reader.u32()? as usize,
        _ => return Err(Error::Corrupt),
    };
    if entries == 0 || entries > count {
        return Err(Error::Corrupt);
    }
    let bytes = reader.rest();
    texts.reserve(entries);
    for _ in 0..entries {
        let text = reader.text()?;
        // SAFETY: nobody uses the text before the check below. An error drops
        // the column.
        texts.push(unsafe { std::str::from_utf8_unchecked(text) });
    }
    // The parts of ASCII are texts, and a long length is not ASCII.
    if !bytes[..bytes.len() - reader.rest().len()].is_ascii() {
        for text in &texts[start..] {
            std::str::from_utf8(text.as_bytes()).map_err(|_| Error::Corrupt)?;
        }
    }
    if code == DICTIONARY {
        let width = bit_width(entries as u64 - 1);
        let from = picked.len();
        unpack(
            reader.take(packed_len(count, width))?,
            count,
            width,
            start as i64,
            picked,
        )?;
        if picked[from..]
            .iter()
            .fold(0, |largest, entry| largest.max(*entry))
            >= texts.len() as u32
        {
            return Err(Error::Corrupt);
        }
    }
    Ok(())
}
