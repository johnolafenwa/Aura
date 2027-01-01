//! Encodes the values of one chunk that are not null, and decodes them.

use std::collections::HashMap;
use std::rc::Rc;

use crate::bytes::{
    bit_width, pack, packed_len, put_text, put_varint, unpack, unzigzag, varint_len, zigzag,
    ByteReader,
};
use crate::error::{Error, Result};

pub const PLAIN: u8 = 0;
pub const RUNS: u8 = 1;
pub const PACKED: u8 = 2;
pub const DELTAS: u8 = 3;
pub const BITS: u8 = 4;
pub const DICTIONARY: u8 = 5;
pub const TEXT: u8 = 6;

/// The smallest of some values and the width of their distances from it.
struct Span {
    min: i64,
    width: u32,
}

fn span(values: impl Iterator<Item = i64> + Clone) -> Span {
    let min = values.clone().min().unwrap_or(0);
    let max = values.max().unwrap_or(0);
    Span {
        min,
        width: bit_width(max.wrapping_sub(min) as u64),
    }
}

fn differences(values: &[i64]) -> impl Iterator<Item = i64> + Clone + '_ {
    values.windows(2).map(|pair| pair[1].wrapping_sub(pair[0]))
}

/// Encodes at least one integer in the smallest way and gives its code.
pub fn encode_ints(values: &[i64], out: &mut Vec<u8>) -> u8 {
    let runs = || values.chunk_by(|a, b| a == b);
    let runs_len: usize = runs()
        .map(|run| varint_len(run.len() as u64) + varint_len(zigzag(run[0])))
        .sum();
    let packed = span(values.iter().copied());
    let deltas = span(differences(values));

    let mut sizes = vec![
        (8 * values.len(), PLAIN),
        (runs_len, RUNS),
        (9 + packed_len(values.len(), packed.width), PACKED),
    ];
    if values.len() >= 2 {
        sizes.push((17 + packed_len(values.len() - 1, deltas.width), DELTAS));
    }
    let code = sizes.into_iter().min().map_or(PLAIN, |(_, code)| code);

    match code {
        RUNS => {
            for run in runs() {
                put_varint(out, run.len() as u64);
                put_varint(out, zigzag(run[0]));
            }
        }
        PACKED => {
            out.extend_from_slice(&packed.min.to_le_bytes());
            out.push(packed.width as u8);
            let offsets = values.iter().map(|v| v.wrapping_sub(packed.min) as u64);
            pack(out, offsets, packed.width);
        }
        DELTAS => {
            out.extend_from_slice(&values[0].to_le_bytes());
            out.extend_from_slice(&deltas.min.to_le_bytes());
            out.push(deltas.width as u8);
            let offsets = differences(values).map(|d| d.wrapping_sub(deltas.min) as u64);
            pack(out, offsets, deltas.width);
        }
        _ => out.extend(values.iter().flat_map(|v| v.to_le_bytes())),
    }
    code
}

pub fn decode_ints(code: u8, reader: &mut ByteReader, count: usize) -> Result<Vec<i64>> {
    match code {
        PLAIN => {
            let bytes = reader.take(8 * count)?.chunks_exact(8);
            bytes.map(|chunk| ByteReader::new(chunk).i64()).collect()
        }
        RUNS => {
            let mut values = Vec::with_capacity(count);
            while values.len() < count {
                let length = reader.varint()?;
                let value = unzigzag(reader.varint()?);
                if length == 0 || length > (count - values.len()) as u64 {
                    return Err(Error::Corrupt);
                }
                values.resize(values.len() + length as usize, value);
            }
            Ok(values)
        }
        PACKED => {
            let min = reader.i64()?;
            let width = u32::from(reader.u8()?);
            let offsets = unpack(reader, count, width)?;
            Ok(offsets
                .into_iter()
                .map(|offset| min.wrapping_add(offset as i64))
                .collect())
        }
        DELTAS if count >= 2 => {
            let mut value = reader.i64()?;
            let min = reader.i64()?;
            let width = u32::from(reader.u8()?);
            let mut values = Vec::with_capacity(count);
            values.push(value);
            for offset in unpack(reader, count - 1, width)? {
                value = value.wrapping_add(min).wrapping_add(offset as i64);
                values.push(value);
            }
            Ok(values)
        }
        _ => Err(Error::Corrupt),
    }
}

/// Encodes at least one text as a dictionary or one by one.
pub fn encode_texts(values: &[&str], out: &mut Vec<u8>) -> u8 {
    let mut positions = HashMap::new();
    let mut distinct = Vec::new();
    let indexes: Vec<u64> = values
        .iter()
        .map(|&value| {
            *positions.entry(value).or_insert_with(|| {
                distinct.push(value);
                distinct.len() as u64 - 1
            })
        })
        .collect();

    let text_len = |value: &&str| varint_len(value.len() as u64) + value.len();
    let width = bit_width(distinct.len() as u64 - 1);
    let dictionary_len =
        4 + distinct.iter().map(text_len).sum::<usize>() + packed_len(values.len(), width);
    if dictionary_len < values.iter().map(text_len).sum() {
        out.extend_from_slice(&(distinct.len() as u32).to_le_bytes());
        distinct
            .iter()
            .for_each(|value| put_text(out, value.as_bytes()));
        pack(out, indexes, width);
        DICTIONARY
    } else {
        values
            .iter()
            .for_each(|value| put_text(out, value.as_bytes()));
        TEXT
    }
}

pub fn decode_texts(code: u8, reader: &mut ByteReader, count: usize) -> Result<Vec<Rc<str>>> {
    let text = |reader: &mut ByteReader| -> Result<Rc<str>> {
        Ok(std::str::from_utf8(reader.text()?)
            .map_err(|_| Error::Corrupt)?
            .into())
    };
    match code {
        DICTIONARY => {
            let distinct = reader.u32()? as usize;
            if distinct == 0 || distinct > count {
                return Err(Error::Corrupt);
            }
            let dictionary = (0..distinct)
                .map(|_| text(reader))
                .collect::<Result<Vec<_>>>()?;
            let indexes = unpack(reader, count, bit_width(distinct as u64 - 1))?;
            let value = |index: u64| {
                dictionary
                    .get(index as usize)
                    .cloned()
                    .ok_or(Error::Corrupt)
            };
            indexes.into_iter().map(value).collect()
        }
        TEXT => (0..count).map(|_| text(reader)).collect(),
        _ => Err(Error::Corrupt),
    }
}
