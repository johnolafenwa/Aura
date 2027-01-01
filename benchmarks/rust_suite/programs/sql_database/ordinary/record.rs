//! The encodings of rows and index keys.

use crate::error::{Error, Result};
use crate::value::{Type, Value};

pub const MAX_ROW: usize = 1024;
pub const MAX_KEY: usize = 512;

const TAG_NULL: u8 = 0;
const TAG_NUMBER: u8 = 1;
const TAG_TEXT: u8 = 2;

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Encodes a row. The rowid column is stored as `NULL`.
pub fn encode_row(values: &[Value], rowid_column: Option<usize>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (index, value) in values.iter().enumerate() {
        match value {
            _ if Some(index) == rowid_column => out.push(TAG_NULL),
            Value::Null => out.push(TAG_NULL),
            Value::Integer(n) | Value::Decimal(n) => {
                out.push(TAG_NUMBER);
                write_varint(&mut out, ((n << 1) ^ (n >> 63)) as u64);
            }
            Value::Text(s) => {
                out.push(TAG_TEXT);
                write_varint(&mut out, s.len() as u64);
                out.extend_from_slice(s.as_bytes());
            }
        }
    }
    if out.len() > MAX_ROW {
        Err(Error::TooLarge)
    } else {
        Ok(out)
    }
}

/// Decodes one value for each type into `out`.
pub fn decode_row(row: &[u8], types: impl Iterator<Item = Type>, out: &mut [Value]) -> Result<()> {
    let mut reader = Reader { rest: row };
    for (slot, ty) in out.iter_mut().zip(types) {
        *slot = match reader.byte()? {
            TAG_NULL => Value::Null,
            TAG_NUMBER => {
                let raw = reader.varint()?;
                let number = (raw >> 1) as i64 ^ -((raw & 1) as i64);
                match ty {
                    Type::Integer => Value::Integer(number),
                    Type::Decimal => Value::Decimal(number),
                    Type::Text => return Err(Error::Corrupt),
                }
            }
            TAG_TEXT if ty == Type::Text => {
                let length = reader.varint()? as usize;
                let bytes = reader.bytes(length)?;
                Value::text(std::str::from_utf8(bytes).map_err(|_| Error::Corrupt)?)
            }
            _ => return Err(Error::Corrupt),
        };
    }
    Ok(())
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let (&first, rest) = self.rest.split_first().ok_or(Error::Corrupt)?;
        self.rest = rest;
        Ok(first)
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.rest.split_at_checked(length).ok_or(Error::Corrupt)?;
        self.rest = rest;
        Ok(bytes)
    }

    fn varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= ((byte & 0x7f) as u64) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(Error::Corrupt)
    }
}

fn sortable(n: i64) -> [u8; 8] {
    ((n as u64) ^ (1 << 63)).to_be_bytes()
}

/// Appends one column of an index key.
pub fn encode_key_part(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(TAG_NULL),
        Value::Integer(n) | Value::Decimal(n) => {
            out.push(TAG_NUMBER);
            out.extend_from_slice(&sortable(*n));
        }
        Value::Text(s) => {
            out.push(TAG_TEXT);
            for &byte in s.as_bytes() {
                out.push(byte);
                if byte == 0 {
                    out.push(0xff);
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
    }
}

/// The key of an index entry, or `too large`. The last eight bytes are the
/// rowid.
pub fn encode_key(row: &[Value], columns: &[usize], rowid: i64) -> Result<Vec<u8>> {
    let mut key = Vec::with_capacity(columns.len() * 16 + 8);
    for &column in columns {
        encode_key_part(&mut key, &row[column]);
    }
    key.extend_from_slice(&sortable(rowid));
    if key.len() > MAX_KEY {
        Err(Error::TooLarge)
    } else {
        Ok(key)
    }
}

pub fn key_rowid(key: &[u8]) -> Result<i64> {
    let bytes = key.last_chunk().ok_or(Error::Corrupt)?;
    Ok((u64::from_be_bytes(*bytes) ^ (1 << 63)) as i64)
}
