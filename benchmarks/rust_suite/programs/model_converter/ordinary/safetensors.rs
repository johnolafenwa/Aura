//! The safetensors format.

use crate::error::{self, Error, Result};
use crate::json::{self, Json};
use crate::kinds::{count_numbers, Kind};
use crate::model::{Entry, Input, Metadata, Tensor, Value};
use std::fmt::Write;

const LONGEST_HEADER: u64 = 100_000_000;
pub const METADATA: &str = "__metadata__";

/// Reads the header of a file. `file` is its place in the model.
pub fn read(input: &Input, file: usize) -> Result<(Vec<Tensor>, Metadata)> {
    let corrupt = |reason: &str| error::corrupt(&input.name, reason);
    let data = &input.data[..];
    let length = data
        .first_chunk()
        .map(|bytes| u64::from_le_bytes(*bytes))
        .ok_or_else(|| corrupt("ends too early"))?;
    if length > LONGEST_HEADER {
        return Err(corrupt("header is too large"));
    }
    let header = data[8..]
        .get(..length as usize)
        .ok_or_else(|| corrupt("ends too early"))?;
    let header = str::from_utf8(header).map_err(|_| corrupt("text is not utf-8"))?;
    if !header.starts_with('{') {
        return Err(corrupt("bad header"));
    }
    let header = Json::parse(header).ok_or_else(|| corrupt("bad header"))?;
    let members = header.as_object().ok_or_else(|| corrupt("bad header"))?;

    let mut metadata = Metadata::default();
    let mut entries = Vec::new();
    for (name, value) in members {
        if name == METADATA {
            metadata = read_metadata(value).ok_or_else(|| corrupt("bad metadata"))?;
        } else {
            entries.push(read_entry(input, file, name, value)?);
        }
    }
    entries.sort_by_key(|entry| (entry.start, entry.end));

    let data_start = 8 + length as usize;
    let data_length = (data.len() - data_start) as u64;
    let mut end = 0;
    let mut tensors = Vec::with_capacity(entries.len());
    for Found {
        mut tensor,
        start,
        end: next,
    } in entries
    {
        if start != end {
            return Err(corrupt(&format!("bad offset of {}", tensor.name)));
        }
        end = next;
        tensor.start = data_start + start as usize;
        tensors.push(tensor);
    }
    if end > data_length {
        return Err(corrupt("ends too early"));
    }
    if end < data_length {
        return Err(corrupt("has bytes after the data"));
    }
    Ok((tensors, metadata))
}

struct Found {
    tensor: Tensor,
    start: u64,
    end: u64,
}

fn read_metadata(value: &Json) -> Option<Metadata> {
    let mut keys = Vec::new();
    for (key, value) in value.as_object()? {
        keys.push((key.clone(), Value::text(value.as_text()?)));
    }
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    Some(Metadata { keys })
}

fn integers(value: &Json) -> Option<Vec<i64>> {
    value.as_list()?.iter().map(Json::as_integer).collect()
}

fn read_entry(input: &Input, file: usize, name: &str, value: &Json) -> Result<Found> {
    let bad =
        |what: &str| -> Error { error::corrupt(&input.name, format!("bad {what} of {name}")) };
    let fields = || {
        let dtype = value.get("dtype")?.as_text()?;
        let shape = integers(value.get("shape")?)?;
        let offsets: [i64; 2] = integers(value.get("data_offsets")?)?.try_into().ok()?;
        Some((dtype, shape, offsets))
    };
    let (dtype, shape, [start, end]) =
        fields().ok_or_else(|| error::corrupt(&input.name, format!("bad entry {name}")))?;
    let kind = Kind::from_dtype(dtype)
        .ok_or_else(|| error::unsupported(format!("{}: type {dtype} of {name}", input.name)))?;
    let shape: Vec<u64> = shape
        .into_iter()
        .map(u64::try_from)
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| bad("shape"))?;
    let count = count_numbers(&shape).ok_or_else(|| bad("shape"))?;
    let start = u64::try_from(start).map_err(|_| bad("offset"))?;
    let end = u64::try_from(end).map_err(|_| bad("offset"))?;
    if end.checked_sub(start) != Some(kind.bytes(count)) {
        return Err(bad("offset"));
    }
    if start > input.data.len() as u64 {
        return Err(error::corrupt(&input.name, "ends too early"));
    }
    let tensor = Tensor {
        name: name.to_owned(),
        kind,
        shape,
        file,
        start: 0,
    };
    Ok(Found { tensor, start, end })
}

/// The length and the header of a file, whose tensors are in order.
pub fn header(metadata: &Metadata, entries: &[Entry]) -> Vec<u8> {
    let mut text = String::from("{");
    if !metadata.keys.is_empty() {
        let mut members: Vec<(&str, &str)> = metadata
            .keys
            .iter()
            .filter_map(|(key, value)| Some((key.as_str(), value.as_text()?)))
            .collect();
        members.sort();
        json::write_quoted(&mut text, METADATA);
        text.push_str(":{");
        for (at, (key, value)) in members.into_iter().enumerate() {
            if at > 0 {
                text.push(',');
            }
            json::write_quoted(&mut text, key);
            text.push(':');
            json::write_quoted(&mut text, value);
        }
        text.push('}');
    }
    let mut offset = 0;
    for entry in entries {
        if text.len() > 1 {
            text.push(',');
        }
        json::write_quoted(&mut text, entry.name);
        let dtype = entry.kind.dtype().expect("the plan has no block types");
        let sizes: Vec<String> = entry.shape.iter().map(u64::to_string).collect();
        let end = offset + entry.bytes;
        write!(
            text,
            ":{{\"dtype\":\"{dtype}\",\"shape\":[{}],\"data_offsets\":[{offset},{end}]}}",
            sizes.join(",")
        )
        .expect("a String takes all");
        offset = end;
    }
    text.push('}');
    while !text.len().is_multiple_of(8) {
        text.push(' ');
    }
    let mut header = (text.len() as u64).to_le_bytes().to_vec();
    header.extend(text.into_bytes());
    header
}
