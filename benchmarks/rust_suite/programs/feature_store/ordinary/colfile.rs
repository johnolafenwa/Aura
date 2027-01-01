//! The columnar files of the store.

use crate::binary::{self, crc32, Input};
use crate::column::{Column, Data, Schema, Table};
use crate::encoding;
use crate::error::{Error, Result};
use crate::value::Type;
use std::path::Path;

const START: &[u8] = b"FSCOL001";
const END: &[u8] = b"FSCOLEND";
const GROUP_ROWS: usize = 4096;

struct Chunk {
    encoding: u8,
    start: usize,
    size: usize,
    crc: u32,
    nulls: usize,
    /// The largest value that is not null.
    largest: i64,
}

struct Group {
    rows: usize,
    chunks: Vec<Chunk>,
}

/// An open file. Its footer was checked, and a chunk is checked when it is read.
pub struct ColumnFile {
    bytes: Vec<u8>,
    pub schema: Schema,
    groups: Vec<Group>,
}

fn write_validity(out: &mut Vec<u8>, valid: &[bool]) {
    for flags in valid.chunks(8) {
        let bits = flags.iter().enumerate();
        out.push(bits.fold(0, |byte, (bit, &flag)| byte | u8::from(flag) << bit));
    }
}

/// Writes the part `rows` of a column and its entry in the footer.
fn write_chunk(
    out: &mut Vec<u8>,
    footer: &mut Vec<u8>,
    column: &Column,
    rows: std::ops::Range<usize>,
) {
    let start = out.len();
    let valid = &column.valid[rows.clone()];
    let nulls = valid.iter().filter(|&&flag| !flag).count();
    if nulls > 0 {
        write_validity(out, valid);
    }
    let (mut least, mut largest) = (0, 0);
    let encoding = match &column.data {
        Data::Numbers(numbers) => {
            let values: Vec<i64> = numbers[rows]
                .iter()
                .zip(valid)
                .filter_map(|(&number, &flag)| flag.then_some(number))
                .collect();
            least = values.iter().copied().min().unwrap_or(0);
            largest = values.iter().copied().max().unwrap_or(0);
            encoding::write_numbers(out, &values)
        }
        Data::Texts(texts) => {
            let values: Vec<&str> = texts[rows]
                .iter()
                .zip(valid)
                .filter_map(|(text, &flag)| flag.then_some(text.as_str()))
                .collect();
            encoding::write_texts(out, &values)
        }
    };
    footer.push(encoding);
    binary::write_varint(footer, (out.len() - start) as u64);
    footer.extend_from_slice(&crc32(&out[start..]).to_le_bytes());
    binary::write_varint(footer, nulls as u64);
    binary::write_zigzag(footer, least);
    binary::write_zigzag(footer, largest);
}

pub fn write_table(table: &Table) -> Vec<u8> {
    let rows = table.rows();
    let mut out = START.to_vec();
    let mut footer = Vec::new();
    binary::write_varint(&mut footer, table.columns.len() as u64);
    for (name, column) in table.names.iter().zip(&table.columns) {
        binary::write_string(&mut footer, name);
        footer.push(column.kind.code());
    }
    binary::write_varint(&mut footer, rows.div_ceil(GROUP_ROWS) as u64);
    for start in (0..rows).step_by(GROUP_ROWS) {
        let end = rows.min(start + GROUP_ROWS);
        binary::write_varint(&mut footer, (end - start) as u64);
        for column in &table.columns {
            write_chunk(&mut out, &mut footer, column, start..end);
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
        let mut start = START.len();
        let data_end = start + data_size;
        for place in 1..=count {
            let rows = input.count()?;
            require(rows == GROUP_ROWS || place == count && (1..GROUP_ROWS).contains(&rows))?;
            let mut chunks = Vec::with_capacity(schema.len());
            for (_, kind) in &schema {
                let encoding = input.byte()?;
                require(encoding::is_for_texts(encoding) == Some(*kind == Type::Str))?;
                let size = input.count()?;
                let crc = input.u32()?;
                let nulls = input.count()?;
                input.zigzag()?; // the least
                let largest = input.zigzag()?;
                require(size <= data_end - start && nulls <= rows)?;
                chunks.push(Chunk {
                    encoding,
                    start,
                    size,
                    crc,
                    nulls,
                    largest,
                });
                start += size;
            }
            groups.push(Group { rows, chunks });
        }
        input.finish()?;
        require(start == data_end)?;
        Ok(ColumnFile {
            bytes,
            schema,
            groups,
        })
    }

    pub fn rows(&self) -> usize {
        self.groups.iter().map(|group| group.rows).sum()
    }

    fn read_chunk(&self, rows: usize, chunk: &Chunk, column: &mut Column) -> Result<()> {
        let bytes = &self.bytes[chunk.start..chunk.start + chunk.size];
        require(crc32(bytes) == chunk.crc)?;
        let mut input = Input::new(bytes);
        let valid = match chunk.nulls {
            0 => vec![true; rows],
            _ => {
                let bits = input.take(rows.div_ceil(8))?;
                let used = (rows - 1) % 8 + 1;
                require(u32::from(bits[bits.len() - 1]) >> used == 0)?;
                (0..rows)
                    .map(|row| bits[row / 8] >> (row % 8) & 1 == 1)
                    .collect()
            }
        };
        let count = valid.iter().filter(|&&flag| flag).count();
        require(count == rows - chunk.nulls)?;
        match &mut column.data {
            Data::Numbers(numbers) => {
                let mut values =
                    encoding::read_numbers(&mut input, chunk.encoding, count)?.into_iter();
                let value_at = |&flag: &bool| if flag { values.next() } else { None };
                numbers.extend(valid.iter().map(value_at).map(Option::unwrap_or_default));
            }
            Data::Texts(texts) => {
                let mut values =
                    encoding::read_texts(&mut input, chunk.encoding, count)?.into_iter();
                let value_at = |&flag: &bool| if flag { values.next() } else { None };
                texts.extend(valid.iter().map(value_at).map(Option::unwrap_or_default));
            }
        }
        column.valid.extend(valid);
        input.finish()
    }

    /// The groups that may have a number of at least `least` in a column.
    pub fn groups_from(&self, place: usize, least: i64) -> Vec<usize> {
        let groups = self.groups.iter().enumerate();
        groups
            .filter(|(_, group)| group.chunks[place].largest >= least)
            .map(|(number, _)| number)
            .collect()
    }

    pub fn read_column(&self, place: usize) -> Result<Column> {
        let groups: Vec<usize> = (0..self.groups.len()).collect();
        self.read_groups(place, &groups)
    }

    /// Reads some groups of a column.
    pub fn read_groups(&self, place: usize, groups: &[usize]) -> Result<Column> {
        let rows = groups.iter().map(|&group| self.groups[group].rows).sum();
        let mut column = Column::with_capacity(self.schema[place].1, rows);
        for &group in groups {
            let group = &self.groups[group];
            self.read_chunk(group.rows, &group.chunks[place], &mut column)?;
        }
        Ok(column)
    }

    /// Reads the whole table.
    pub fn read_table(&self) -> Result<Table> {
        let columns = (0..self.schema.len()).map(|place| self.read_column(place));
        Ok(Table {
            names: self.schema.iter().map(|(name, _)| name.clone()).collect(),
            columns: columns.collect::<Result<_>>()?,
        })
    }
}
