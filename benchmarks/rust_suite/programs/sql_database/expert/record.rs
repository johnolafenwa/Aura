//! The encodings of rows and index keys.

use std::cell::Cell;

use crate::error::{Error, Result};
use crate::value::{Type, Value};

pub const MAX_ROW: usize = 1024;
pub const MAX_KEY: usize = 512;

const TAG_NULL: u8 = 0;
const TAG_NUMBER: u8 = 1;
const TAG_TEXT: u8 = 2;

/// Starts a table leaf cell in `cell`.
pub fn begin_cell(cell: &mut Vec<u8>, rowid: i64) {
    cell.clear();
    cell.extend_from_slice(&rowid.to_le_bytes());
    cell.extend_from_slice(&[0; 2]);
}

/// Fills in the row length of a table leaf cell.
pub fn finish_cell(cell: &mut [u8]) -> Result<()> {
    let length = cell.len() - 10;
    if length > MAX_ROW {
        return Err(Error::TooLarge);
    }
    cell[8..10].copy_from_slice(&(length as u16).to_le_bytes());
    Ok(())
}

/// Appends one column of a row.
#[inline]
pub fn encode_column(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(TAG_NULL),
        Value::Integer(n) | Value::Decimal(n) => {
            out.push(TAG_NUMBER);
            write_varint(out, ((n << 1) ^ (n >> 63)) as u64);
        }
        Value::Text(s) => {
            out.push(TAG_TEXT);
            write_varint(out, s.len() as u64);
            out.extend_from_slice(s);
        }
    }
}

#[inline]
fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Reads the columns of a row in order.
pub struct RowReader<'a> {
    row: &'a [u8],
    at: usize,
}

impl<'a> RowReader<'a> {
    #[inline]
    pub fn new(row: &'a [u8]) -> Self {
        RowReader { row, at: 0 }
    }

    pub fn position(&self) -> usize {
        self.at
    }

    #[inline]
    fn byte(&mut self) -> Result<u8> {
        let byte = *self.row.get(self.at).ok_or(Error::Corrupt)?;
        self.at += 1;
        Ok(byte)
    }

    #[inline]
    fn varint(&mut self) -> Result<u64> {
        let mut byte = self.byte()?;
        let mut value = (byte & 0x7f) as u64;
        let mut shift = 7;
        while byte >= 0x80 {
            if shift > 63 {
                return Err(Error::Corrupt);
            }
            byte = self.byte()?;
            value |= ((byte & 0x7f) as u64) << shift;
            shift += 7;
        }
        Ok(value)
    }

    #[inline]
    fn text(&mut self) -> Result<&'a [u8]> {
        let length = self.varint()?;
        if length > (self.row.len() - self.at) as u64 {
            return Err(Error::Corrupt);
        }
        let start = self.at;
        self.at += length as usize;
        Ok(&self.row[start..self.at])
    }

    #[inline]
    pub fn value(&mut self, ty: Type) -> Result<Value<'a>> {
        match self.byte()? {
            TAG_NULL => Ok(Value::Null),
            TAG_NUMBER => {
                let raw = self.varint()?;
                let number = (raw >> 1) as i64 ^ -((raw & 1) as i64);
                match ty {
                    Type::Integer => Ok(Value::Integer(number)),
                    Type::Decimal => Ok(Value::Decimal(number)),
                    Type::Text => Err(Error::Corrupt),
                }
            }
            TAG_TEXT if ty == Type::Text => Ok(Value::Text(self.text()?)),
            _ => Err(Error::Corrupt),
        }
    }

    #[inline]
    pub fn skip(&mut self) -> Result<()> {
        match self.byte()? {
            TAG_NULL => Ok(()),
            TAG_NUMBER => self.varint().map(|_| ()),
            TAG_TEXT => self.text().map(|_| ()),
            _ => Err(Error::Corrupt),
        }
    }
}

/// Which columns of a source a statement uses.
#[derive(Clone, Copy)]
pub struct Used<'a> {
    pub flags: &'a [Cell<bool>],
    /// One more than the last used column.
    pub end: usize,
}

impl<'a> Used<'a> {
    pub fn new(flags: &'a [Cell<bool>]) -> Self {
        Used {
            flags,
            end: flags.iter().rposition(Cell::get).map_or(0, |last| last + 1),
        }
    }
}

#[inline]
fn sortable(n: i64) -> [u8; 8] {
    ((n as u64) ^ (1 << 63)).to_be_bytes()
}

/// Appends one column of an index key.
#[inline]
pub fn encode_key_part(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(TAG_NULL),
        Value::Integer(n) | Value::Decimal(n) => {
            let mut part = [TAG_NUMBER; 9];
            part[1..].copy_from_slice(&sortable(*n));
            out.extend_from_slice(&part);
        }
        Value::Text(s) => {
            out.push(TAG_TEXT);
            let mut rest = *s;
            while let Some(zero) = rest.iter().position(|&b| b == 0) {
                out.extend_from_slice(&rest[..=zero]);
                out.push(0xff);
                rest = &rest[zero + 1..];
            }
            out.extend_from_slice(rest);
            out.extend_from_slice(&[0, 0]);
        }
    }
}

/// Makes `cell` the index leaf cell of a row, or fails with `too large`. The
/// key starts at its third byte and ends with the rowid.
#[inline]
pub fn encode_index_cell<'v>(
    cell: &mut Vec<u8>,
    columns: &[usize],
    rowid: i64,
    value: impl Fn(usize) -> Value<'v>,
) -> Result<()> {
    cell.clear();
    cell.extend_from_slice(&[0; 2]);
    for &column in columns {
        encode_key_part(cell, &value(column));
    }
    cell.extend_from_slice(&sortable(rowid));
    let length = cell.len() - 2;
    if length > MAX_KEY {
        return Err(Error::TooLarge);
    }
    cell[..2].copy_from_slice(&(length as u16).to_le_bytes());
    Ok(())
}

#[inline]
pub fn key_rowid(key: &[u8]) -> Result<i64> {
    let bytes = key.last_chunk().ok_or(Error::Corrupt)?;
    Ok((u64::from_be_bytes(*bytes) ^ (1 << 63)) as i64)
}
