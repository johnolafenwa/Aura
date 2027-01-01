//! The columnar files of the store.

use crate::binary::{self, crc32, Input};
use crate::column::{gather, Column, Schema};
use crate::encoding::{self, Bytes, Written};
use crate::error::{Error, Result};
use crate::value::Type;
use std::path::Path;

const START: &[u8] = b"FSCOL001";
/// Together with the size and the checksum before it, this is the room that decoding
/// needs behind the chunks.
const END: &[u8] = b"FSCOLEND";
const GROUP_ROWS: usize = 4096;

struct Chunk {
    encoding: u8,
    start: usize,
    size: usize,
    crc: u32,
    nulls: usize,
    least: i64,
    largest: i64,
}

/// An open file. Its footer was checked, and a chunk is checked when it is read.
pub struct ColumnFile {
    bytes: Vec<u8>,
    pub schema: Schema,
    /// The rows of each group.
    groups: Vec<usize>,
    /// The chunks of each group, one for each column.
    chunks: Vec<Chunk>,
}

/// The rows of a table that are written.
#[derive(Clone, Copy)]
pub enum Rows<'a> {
    /// So many from the first.
    All(usize),
    These(&'a [u32]),
}

impl Rows<'_> {
    pub fn len(&self) -> usize {
        match self {
            Rows::All(count) => *count,
            Rows::These(rows) => rows.len(),
        }
    }
}

fn write_validity(out: &mut Vec<u8>, valid: impl Iterator<Item = bool>) {
    let (mut byte, mut bit) = (0, 0);
    for flag in valid {
        byte |= u8::from(flag) << bit;
        bit += 1;
        if bit == 8 {
            out.push(byte);
            (byte, bit) = (0, 0);
        }
    }
    if bit > 0 {
        out.push(byte);
    }
}

/// Takes the nulls out of some values, and writes the bits for them when there are any.
/// Gives the number of nulls.
fn drop_nulls(
    out: &mut Vec<u8>,
    valid: impl Iterator<Item = bool> + Clone,
    values: &mut Vec<i64>,
) -> usize {
    let count = valid.clone().filter(|&valid| valid).count();
    let nulls = values.len() - count;
    if nulls > 0 {
        write_validity(out, valid.clone());
        let mut kept = 0;
        for (place, valid) in valid.enumerate() {
            values[kept] = values[place];
            kept += usize::from(valid);
        }
        values.truncate(kept);
    }
    nulls
}

/// Writes a table with these columns.
pub fn write_table(schema: &[(String, Type)], columns: &[&Column], rows: Rows) -> Vec<u8> {
    let count = rows.len();
    let mut out = Vec::with_capacity(count * columns.len() * 3 + 4096);
    out.extend_from_slice(START);
    let mut footer = Vec::new();
    binary::write_varint(&mut footer, columns.len() as u64);
    for (name, kind) in schema {
        binary::write_string(&mut footer, name);
        footer.push(kind.code());
    }
    binary::write_varint(&mut footer, count.div_ceil(GROUP_ROWS) as u64);
    let mut buffer = Vec::with_capacity(GROUP_ROWS);
    for first in (0..count).step_by(GROUP_ROWS) {
        let end = count.min(first + GROUP_ROWS);
        binary::write_varint(&mut footer, (end - first) as u64);
        for column in columns {
            let start = out.len();
            let mut nulls = 0;
            buffer.clear();
            let values = match (rows, &column.valid) {
                (Rows::All(_), None) => &column.numbers[first..end],
                (Rows::All(_), Some(valid)) => {
                    buffer.extend_from_slice(&column.numbers[first..end]);
                    let valid = valid[first..end].iter().copied();
                    nulls = drop_nulls(&mut out, valid, &mut buffer);
                    &buffer
                }
                (Rows::These(rows), valid) => {
                    let rows = &rows[first..end];
                    gather(&column.numbers, rows, &mut buffer);
                    if let Some(valid) = valid {
                        let valid = rows.iter().map(|&row| valid[row as usize]);
                        nulls = drop_nulls(&mut out, valid, &mut buffer);
                    }
                    &buffer
                }
            };
            let written = match column.kind {
                Type::Str => Written {
                    encoding: encoding::write_texts(&mut out, values),
                    least: 0,
                    largest: 0,
                },
                _ => encoding::write_numbers(&mut out, values),
            };
            footer.push(written.encoding);
            binary::write_varint(&mut footer, (out.len() - start) as u64);
            footer.extend_from_slice(&crc32(&out[start..]).to_le_bytes());
            binary::write_varint(&mut footer, nulls as u64);
            binary::write_zigzag(&mut footer, written.least);
            binary::write_zigzag(&mut footer, written.largest);
        }
    }
    out.extend_from_slice(&footer);
    out.extend_from_slice(&(footer.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(&footer).to_le_bytes());
    out.extend_from_slice(END);
    out
}

fn require(condition: bool) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Corrupt)
    }
}

impl ColumnFile {
    pub fn open(path: &Path) -> Result<Self> {
        Self::parse(std::fs::read(path)?)
    }

    fn parse(bytes: Vec<u8>) -> Result<Self> {
        let inner = bytes
            .strip_prefix(START)
            .and_then(|rest| rest.strip_suffix(END))
            .ok_or(Error::Corrupt)?;
        let (inner, lengths) = inner.split_last_chunk::<8>().ok_or(Error::Corrupt)?;
        let mut lengths = Input::new(lengths);
        let (footer_size, footer_crc) = (lengths.u32()? as usize, lengths.u32()?);
        let data_size = inner.len().checked_sub(footer_size).ok_or(Error::Corrupt)?;
        let footer = &inner[data_size..];
        require(crc32(footer) == footer_crc)?;

        let mut input = Input::new(footer);
        let mut schema = Schema::new();
        for _ in 0..input.varint()? {
            let name = input.string()?.to_string();
            let kind = Type::from_code(input.byte()?).ok_or(Error::Corrupt)?;
            schema.push((name, kind));
        }
        let count = input.varint()?;
        let mut groups = Vec::new();
        let mut chunks = Vec::new();
        let mut start = START.len();
        let data_end = start + data_size;
        for place in 1..=count {
            let rows = input.count()?;
            require(rows == GROUP_ROWS || place == count && (1..GROUP_ROWS).contains(&rows))?;
            for (_, kind) in &schema {
                let encoding = input.byte()?;
                require(encoding::is_for_texts(encoding) == Some(*kind == Type::Str))?;
                let size = input.count()?;
                let chunk = Chunk {
                    encoding,
                    start,
                    size,
                    crc: input.u32()?,
                    nulls: input.count()?,
                    least: input.zigzag()?,
                    largest: input.zigzag()?,
                };
                require(size <= data_end - start && chunk.nulls <= rows)?;
                chunks.push(chunk);
                start += size;
            }
            groups.push(rows);
        }
        input.finish()?;
        require(start == data_end)?;
        Ok(ColumnFile {
            bytes,
            schema,
            groups,
            chunks,
        })
    }

    /// The bytes of the whole file.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn rows(&self) -> usize {
        self.groups.iter().sum()
    }

    fn chunk(&self, group: usize, place: usize) -> &Chunk {
        &self.chunks[group * self.schema.len() + place]
    }

    /// The checked bytes of the values of a chunk, and their number. When there are
    /// nulls the flags go to `valid`.
    fn open_chunk(
        &self,
        group: usize,
        place: usize,
        valid: &mut Option<Vec<bool>>,
        start: usize,
    ) -> Result<(Bytes<'_>, usize)> {
        require(place < self.schema.len())?;
        let rows = self.groups[group];
        let chunk = self.chunk(group, place);
        let bytes = Bytes::new(&self.bytes, chunk.start, chunk.size);
        let mut bytes = bytes.ok_or(Error::Corrupt)?;
        require(crc32(bytes.get()) == chunk.crc)?;
        if chunk.nulls == 0 {
            if let Some(valid) = valid {
                valid.resize(start + rows, true);
            }
            return Ok((bytes, rows));
        }
        let mut input = Input::new(bytes.get());
        let bits = input.take(rows.div_ceil(8))?;
        let used = (rows - 1) % 8 + 1;
        require(u32::from(bits[bits.len() - 1]) >> used == 0)?;
        bytes.skip_to(&input);
        let valid = valid.get_or_insert_with(|| vec![true; start]);
        valid.extend((0..rows).map(|row| bits[row / 8] >> (row % 8) & 1 == 1));
        let count = bits.iter().map(|byte| byte.count_ones() as usize).sum();
        require(count == rows - chunk.nulls)?;
        Ok((bytes, count))
    }

    /// Adds the values of a chunk to a column.
    fn read_chunk(&self, group: usize, place: usize, column: &mut Column) -> Result<()> {
        let start = column.numbers.len();
        let (bytes, count) = self.open_chunk(group, place, &mut column.valid, start)?;
        let rows = self.groups[group];
        let encoding = self.chunk(group, place).encoding;
        match column.kind {
            Type::Str => encoding::read_texts(bytes, encoding, count, &mut column.numbers)?,
            _ => encoding::read_numbers(bytes, encoding, count, &mut column.numbers)?,
        }
        if let (Some(valid), true) = (&column.valid, count < rows) {
            // The values move to their rows, the last one first.
            let numbers = &mut column.numbers;
            numbers.resize(start + rows, 0);
            let mut next = start + count;
            for row in (start..start + rows).rev() {
                if valid[row] {
                    next -= 1;
                    numbers[row] = numbers[next];
                } else {
                    numbers[row] = 0;
                }
            }
        }
        Ok(())
    }

    /// Adds the values of some rows, in ascending order, to a column. `first` is the
    /// number of the first row of this file.
    pub fn read_rows(
        &self,
        place: usize,
        mut rows: &[u32],
        first: usize,
        column: &mut Column,
    ) -> Result<()> {
        let mut start = first;
        let mut chunk = Column::new(column.kind);
        for (group, &size) in self.groups.iter().enumerate() {
            let end = start + size;
            let count = rows.partition_point(|&row| (row as usize) < end);
            let (here, rest) = rows.split_at(count);
            if !here.is_empty() {
                chunk.numbers.clear();
                chunk.valid = None;
                self.read_chunk(group, place, &mut chunk)?;
                let here: Vec<u32> = here.iter().map(|&row| row - start as u32).collect();
                column.append(&chunk.take(&here));
            }
            (rows, start) = (rest, end);
        }
        Ok(())
    }

    /// The groups that may have a number from `least` to `largest` in a column.
    pub fn groups_with(&self, place: usize, least: i64, largest: i64) -> Vec<usize> {
        let groups = 0..self.groups.len();
        if place >= self.schema.len() {
            return groups.collect();
        }
        groups
            .filter(|&group| {
                let chunk = self.chunk(group, place);
                chunk.largest >= least && chunk.least <= largest
            })
            .collect()
    }

    /// Adds some groups of a column to another column.
    pub fn read_groups(&self, place: usize, groups: &[usize], column: &mut Column) -> Result<()> {
        let rows = groups.iter().map(|&group| self.groups[group]).sum();
        column.numbers.reserve(rows);
        for &group in groups {
            self.read_chunk(group, place, column)?;
        }
        Ok(())
    }

    /// Adds a column of the file to another column.
    pub fn read_column(&self, place: usize, column: &mut Column) -> Result<()> {
        column.numbers.reserve(self.rows());
        for group in 0..self.groups.len() {
            self.read_chunk(group, place, column)?;
        }
        Ok(())
    }

    /// Looks at everything to see if it is good.
    pub fn check(&self) -> Result<()> {
        for group in 0..self.groups.len() {
            for (place, &(_, kind)) in self.schema.iter().enumerate() {
                let (bytes, count) = self.open_chunk(group, place, &mut None, 0)?;
                let encoding = self.chunk(group, place).encoding;
                match kind {
                    Type::Str => encoding::check_texts(bytes, encoding, count)?,
                    _ => encoding::check_numbers(bytes, encoding, count)?,
                }
            }
        }
        Ok(())
    }
}
