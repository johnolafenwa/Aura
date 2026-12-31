//! The GGUF format, version 3.

use crate::error::{self, Error, Result};
use crate::kinds::{count_numbers, Kind, MOST_NUMBERS};
use crate::model::{Entry, Input, Items, Metadata, Tensor, Value, ValueType};
use std::collections::HashSet;
use std::fmt::Display;

const MAGIC: &[u8] = b"GGUF";
const VERSION: u32 = 3;
pub const DEFAULT_ALIGNMENT: u64 = 32;
pub const LARGEST_ALIGNMENT: u64 = 65536;
pub const MOST_DIMENSIONS: usize = 4;
pub const LONGEST_NAME: usize = 63;

/// Reads the values of a file one after the other.
struct Reader<'a> {
    file: &'a str,
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn corrupt(&self, reason: impl Display) -> Error {
        error::corrupt(self.file, reason)
    }

    fn ends(&self) -> Error {
        self.corrupt("ends too early")
    }

    fn left(&self) -> usize {
        self.data.len() - self.at
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let bytes = self.data[self.at..]
            .get(..count)
            .ok_or_else(|| self.ends())?;
        self.at += count;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let bytes = self.take(N)?;
        Ok(bytes.try_into().expect("take gives as many bytes"))
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_le_bytes)
    }

    /// A length or a count, which cannot be above the number of bytes left.
    fn count(&mut self) -> Result<usize> {
        let count = self.u64()?;
        if count > self.left() as u64 {
            return Err(self.ends());
        }
        Ok(count as usize)
    }

    fn text(&mut self) -> Result<String> {
        let length = self.count()?;
        let bytes = self.take(length)?;
        str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| self.corrupt("text is not utf-8"))
    }

    fn many<T>(&mut self, count: usize, read: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        (0..count).map(|_| read(self)).collect()
    }

    fn items(&mut self, item_type: ValueType, count: usize, key: &str) -> Result<Items> {
        Ok(match item_type {
            ValueType::U8 => Items::Unsigned(self.many(count, |r| Ok(r.array::<1>()?[0].into()))?),
            ValueType::I8 => {
                Items::Signed(self.many(count, |r| Ok(i8::from_le_bytes(r.array()?).into()))?)
            }
            ValueType::U16 => {
                Items::Unsigned(self.many(count, |r| Ok(u16::from_le_bytes(r.array()?).into()))?)
            }
            ValueType::I16 => {
                Items::Signed(self.many(count, |r| Ok(i16::from_le_bytes(r.array()?).into()))?)
            }
            ValueType::U32 => Items::Unsigned(self.many(count, |r| Ok(r.u32()?.into()))?),
            ValueType::I32 => {
                Items::Signed(self.many(count, |r| Ok(i32::from_le_bytes(r.array()?).into()))?)
            }
            ValueType::F32 => Items::Float(self.many(count, Self::u32)?),
            ValueType::Bool => Items::Bool(self.many(count, |r| match r.array()? {
                [0] => Ok(false),
                [1] => Ok(true),
                _ => Err(r.corrupt(format!("bad bool in {key}"))),
            })?),
            ValueType::Str => Items::Text(self.many(count, Self::text)?),
            ValueType::U64 => Items::Unsigned(self.many(count, Self::u64)?),
            ValueType::I64 => {
                Items::Signed(self.many(count, |r| Ok(i64::from_le_bytes(r.array()?)))?)
            }
            ValueType::F64 => Items::Double(self.many(count, Self::u64)?),
        })
    }

    fn value(&mut self, key: &str) -> Result<Value> {
        let mut number = self.u32()?;
        let is_array = number == ValueType::ARRAY;
        if is_array {
            number = self.u32()?;
            if number == ValueType::ARRAY {
                let file = self.file;
                return Err(error::unsupported(format!("{file}: nested array in {key}")));
            }
        }
        let item_type = ValueType::from_number(number)
            .ok_or_else(|| self.corrupt(format!("bad type {number} of {key}")))?;
        let count = if is_array { self.count()? } else { 1 };
        Ok(Value {
            item_type,
            is_array,
            items: self.items(item_type, count, key)?,
        })
    }

    fn metadata(&mut self, count: usize) -> Result<Metadata> {
        let mut metadata = Metadata::default();
        let mut seen = HashSet::new();
        for _ in 0..count {
            let key = self.text()?;
            if !seen.insert(key.clone()) {
                return Err(self.corrupt(format!("repeated key {key}")));
            }
            let value = self.value(&key)?;
            metadata.keys.push((key, value));
        }
        Ok(metadata)
    }

    fn alignment(&self, metadata: &Metadata) -> Result<u64> {
        let Some(value) = metadata.get("general.alignment") else {
            return Ok(DEFAULT_ALIGNMENT);
        };
        value
            .as_count()
            .filter(|_| value.item_type == ValueType::U32)
            .filter(|&alignment| is_alignment(alignment))
            .ok_or_else(|| self.corrupt("bad alignment"))
    }

    /// An entry of the table, with the offset of its data as its start.
    fn tensor(&mut self, file: usize) -> Result<Tensor> {
        let name = self.text()?;
        let bad_shape = || error::corrupt(self.file, format!("bad shape of {name}"));
        let dimensions = self.u32()? as usize;
        if dimensions > MOST_DIMENSIONS {
            return Err(bad_shape());
        }
        let mut shape = Vec::with_capacity(dimensions);
        for _ in 0..dimensions {
            let size = self.u64()?;
            if size > MOST_NUMBERS {
                return Err(bad_shape());
            }
            shape.push(size);
        }
        shape.reverse();
        let number = self.u32()?;
        let kind = Kind::from_gguf_number(number)
            .ok_or_else(|| error::unsupported(format!("{}: type {number} of {name}", self.file)))?;
        if count_numbers(&shape).is_none() || !kind.fits(&shape) {
            return Err(bad_shape());
        }
        let offset = self.u64()?;
        if offset > self.data.len() as u64 {
            return Err(self.ends());
        }
        Ok(Tensor {
            name,
            kind,
            shape,
            file,
            start: offset as usize,
        })
    }
}

pub fn is_alignment(number: u64) -> bool {
    number.is_power_of_two() && number <= LARGEST_ALIGNMENT
}

/// Reads the header of a file. `file` is its place in the model.
pub fn read(input: &Input, file: usize) -> Result<(Vec<Tensor>, Metadata)> {
    let mut reader = Reader {
        file: &input.name,
        data: &input.data,
        at: 0,
    };
    if reader.take(MAGIC.len())? != MAGIC {
        return Err(reader.corrupt("bad magic"));
    }
    let version = reader.u32()?;
    if version != VERSION {
        return Err(error::unsupported(format!(
            "{}: version {version}",
            input.name
        )));
    }
    let tensor_count = reader.count()?;
    let key_count = reader.count()?;
    let metadata = reader.metadata(key_count)?;
    let alignment = reader.alignment(&metadata)?;

    let mut tensors: Vec<Tensor> = Vec::new();
    let mut names = HashSet::new();
    for _ in 0..tensor_count {
        let tensor = reader.tensor(file)?;
        if !names.insert(tensor.name.clone()) {
            return Err(reader.corrupt(format!("repeated tensor {}", tensor.name)));
        }
        tensors.push(tensor);
    }

    let length = input.data.len() as u64;
    let data_start = (reader.at as u64).next_multiple_of(alignment);
    let mut end = data_start;
    for tensor in &mut tensors {
        let start = data_start + tensor.start as u64;
        if start != end {
            return Err(reader.corrupt(format!("bad offset of {}", tensor.name)));
        }
        end = start + tensor.bytes();
        if end > length {
            return Err(reader.ends());
        }
        end = end.next_multiple_of(alignment);
        tensor.start = start as usize;
    }
    if length > end {
        return Err(reader.corrupt("has bytes after the data"));
    }
    Ok((tensors, metadata))
}

fn write_text(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u64).to_le_bytes());
    out.extend(text.as_bytes());
}

fn write_value(out: &mut Vec<u8>, value: &Value) {
    if value.is_array {
        out.extend(ValueType::ARRAY.to_le_bytes());
    }
    out.extend(value.item_type.number().to_le_bytes());
    if value.is_array {
        out.extend((value.len() as u64).to_le_bytes());
    }
    // Integers are kept with 64 bits, and the low bytes are those of the smaller types.
    let width = value.item_type.width();
    match &value.items {
        Items::Signed(items) => {
            out.extend(
                items
                    .iter()
                    .flat_map(|item| item.to_le_bytes().into_iter().take(width)),
            );
        }
        Items::Unsigned(items) => {
            out.extend(
                items
                    .iter()
                    .flat_map(|item| item.to_le_bytes().into_iter().take(width)),
            );
        }
        Items::Float(items) => out.extend(items.iter().flat_map(|bits| bits.to_le_bytes())),
        Items::Double(items) => out.extend(items.iter().flat_map(|bits| bits.to_le_bytes())),
        Items::Bool(items) => out.extend(items.iter().map(|&item| u8::from(item))),
        Items::Text(items) => items.iter().for_each(|item| write_text(out, item)),
    }
}

/// Everything of a file before the data of its tensors, with the zeros after it.
pub fn header(metadata: &Metadata, entries: &[Entry], alignment: u64) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(VERSION.to_le_bytes());
    out.extend((entries.len() as u64).to_le_bytes());
    out.extend((metadata.keys.len() as u64).to_le_bytes());
    for (key, value) in &metadata.keys {
        write_text(&mut out, key);
        write_value(&mut out, value);
    }
    let mut offset = 0;
    for entry in entries {
        write_text(&mut out, entry.name);
        out.extend((entry.shape.len() as u32).to_le_bytes());
        for size in entry.shape.iter().rev() {
            out.extend(size.to_le_bytes());
        }
        out.extend(entry.kind.gguf_number().to_le_bytes());
        out.extend(u64::to_le_bytes(offset));
        offset += entry.bytes.next_multiple_of(alignment);
    }
    out.resize(out.len().next_multiple_of(alignment as usize), 0);
    out
}
