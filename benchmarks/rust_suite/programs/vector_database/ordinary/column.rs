//! The values of one field for every slot.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::bytes::{Decoder, Encoder};
use crate::error::{ensure, Fault, Result};
use crate::value::{FieldType, Value};

pub enum Column {
    Int(Vec<Option<i64>>),
    Bool(Vec<Option<bool>>),
    Text(Vec<Option<String>>),
    Tags(Vec<Option<Vec<String>>>),
}

impl Column {
    pub fn new(kind: FieldType) -> Column {
        match kind {
            FieldType::Int => Column::Int(Vec::new()),
            FieldType::Bool => Column::Bool(Vec::new()),
            FieldType::Text => Column::Text(Vec::new()),
            FieldType::Tags => Column::Tags(Vec::new()),
        }
    }

    /// Adds the value of the next slot, which fits the column's type.
    pub fn push(&mut self, value: Value) {
        match self {
            Column::Int(values) => values.push(None),
            Column::Bool(values) => values.push(None),
            Column::Text(values) => values.push(None),
            Column::Tags(values) => values.push(None),
        }
        self.set(self.len() as u32 - 1, value);
    }

    fn len(&self) -> usize {
        match self {
            Column::Int(values) => values.len(),
            Column::Bool(values) => values.len(),
            Column::Text(values) => values.len(),
            Column::Tags(values) => values.len(),
        }
    }

    pub fn set(&mut self, slot: u32, value: Value) {
        let slot = slot as usize;
        match (self, value) {
            (Column::Int(values), Value::Int(value)) => values[slot] = Some(value),
            (Column::Bool(values), Value::Bool(value)) => values[slot] = Some(value),
            (Column::Text(values), Value::Text(value)) => values[slot] = Some(value),
            (Column::Tags(values), Value::Tags(value)) => values[slot] = Some(value),
            (Column::Int(values), _) => values[slot] = None,
            (Column::Bool(values), _) => values[slot] = None,
            (Column::Text(values), _) => values[slot] = None,
            (Column::Tags(values), _) => values[slot] = None,
        }
    }

    pub fn get(&self, slot: u32) -> Value {
        let slot = slot as usize;
        match self {
            Column::Int(values) => values[slot].map(Value::Int),
            Column::Bool(values) => values[slot].map(Value::Bool),
            Column::Text(values) => values[slot].clone().map(Value::Text),
            Column::Tags(values) => values[slot].clone().map(Value::Tags),
        }
        .unwrap_or(Value::Null)
    }

    pub fn is_null(&self, slot: u32) -> bool {
        let slot = slot as usize;
        match self {
            Column::Int(values) => values[slot].is_none(),
            Column::Bool(values) => values[slot].is_none(),
            Column::Text(values) => values[slot].is_none(),
            Column::Tags(values) => values[slot].is_none(),
        }
    }

    /// How the slot's value compares with one of the same type. `None` when it
    /// is null.
    pub fn compare(&self, slot: u32, value: &Value) -> Option<Ordering> {
        let slot = slot as usize;
        match (self, value) {
            (Column::Int(values), Value::Int(value)) => values[slot].map(|v| v.cmp(value)),
            (Column::Bool(values), Value::Bool(value)) => values[slot].map(|v| v.cmp(value)),
            (Column::Text(values), Value::Text(value)) => {
                values[slot].as_ref().map(|v| v.cmp(value))
            }
            _ => None,
        }
    }

    pub fn has_tag(&self, slot: u32, tag: &str) -> bool {
        match self {
            Column::Tags(values) => values[slot as usize]
                .as_ref()
                .is_some_and(|tags| tags.iter().any(|t| t == tag)),
            _ => false,
        }
    }

    pub fn encode(&self, out: &mut Encoder) {
        match self {
            Column::Int(values) => {
                encode_present(values, out);
                for value in values.iter().flatten() {
                    out.zigzag(*value);
                }
            }
            Column::Bool(values) => {
                encode_present(values, out);
                out.bits(values.iter().flatten().copied());
            }
            Column::Text(values) => {
                encode_present(values, out);
                let places = encode_dictionary(values.iter().flatten(), out);
                for value in values.iter().flatten() {
                    out.varint(places[value.as_str()]);
                }
            }
            Column::Tags(values) => {
                encode_present(values, out);
                let places = encode_dictionary(values.iter().flatten().flatten(), out);
                for tags in values.iter().flatten() {
                    out.varint(tags.len() as u64);
                    for tag in tags {
                        out.varint(places[tag.as_str()]);
                    }
                }
            }
        }
    }

    /// Reads the values of `slots` slots.
    pub fn decode(kind: FieldType, slots: usize, input: &mut Decoder) -> Result<Column> {
        let present = input.bits(slots)?;
        Ok(match kind {
            FieldType::Int => Column::Int(fill(&present, || input.zigzag())?),
            FieldType::Bool => {
                let count = present.iter().filter(|present| **present).count();
                let mut flags = input.bits(count)?.into_iter();
                Column::Bool(fill(&present, || flags.next().ok_or(Fault::Corrupt))?)
            }
            FieldType::Text => {
                let texts = decode_dictionary(input)?;
                Column::Text(fill(&present, || entry(&texts, input))?)
            }
            FieldType::Tags => {
                let texts = decode_dictionary(input)?;
                Column::Tags(fill(&present, || {
                    let count = input.count()?;
                    let tags = (0..count)
                        .map(|_| entry(&texts, input))
                        .collect::<Result<Vec<String>>>()?;
                    ensure(tags.is_sorted_by(|a, b| a < b), Fault::Corrupt)?;
                    Ok(tags)
                })?)
            }
        })
    }
}

fn encode_present<T>(values: &[Option<T>], out: &mut Encoder) {
    out.bits(values.iter().map(Option::is_some));
}

/// Writes the different texts in order of first appearance and gives the
/// place of each.
fn encode_dictionary<'a>(
    texts: impl Iterator<Item = &'a String>,
    out: &mut Encoder,
) -> HashMap<&'a str, u64> {
    let mut places = HashMap::new();
    let mut entries: Vec<&str> = Vec::new();
    for text in texts {
        places.entry(text.as_str()).or_insert_with(|| {
            entries.push(text);
            entries.len() as u64 - 1
        });
    }
    out.varint(entries.len() as u64);
    for text in entries {
        out.string(text);
    }
    places
}

fn decode_dictionary<'a>(input: &mut Decoder<'a>) -> Result<Vec<&'a str>> {
    let count = input.count()?;
    (0..count).map(|_| input.string()).collect()
}

fn entry(texts: &[&str], input: &mut Decoder) -> Result<String> {
    let place = input.varint()? as usize;
    texts
        .get(place)
        .map(|text| text.to_string())
        .ok_or(Fault::Corrupt)
}

/// A value from `read` for each slot that has one.
fn fill<T>(present: &[bool], mut read: impl FnMut() -> Result<T>) -> Result<Vec<Option<T>>> {
    present
        .iter()
        .map(|present| present.then(&mut read).transpose())
        .collect()
}
