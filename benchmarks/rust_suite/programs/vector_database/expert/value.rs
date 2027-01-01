//! Payload values and their types.

use crate::bytes::{Decoder, Encoder};
use crate::error::{Fault, Result};
use crate::math::write_int;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Int,
    Bool,
    Text,
    Tags,
}

impl FieldType {
    pub fn from_name(name: &str) -> Option<FieldType> {
        Some(match name {
            "int" => FieldType::Int,
            "bool" => FieldType::Bool,
            "text" => FieldType::Text,
            "tags" => FieldType::Tags,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            FieldType::Int => "int",
            FieldType::Bool => "bool",
            FieldType::Text => "text",
            FieldType::Tags => "tags",
        }
    }

    pub fn code(self) -> u8 {
        self as u8 + 1
    }

    pub fn from_code(code: u8) -> Option<FieldType> {
        [
            FieldType::Int,
            FieldType::Bool,
            FieldType::Text,
            FieldType::Tags,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
    }
}

/// Texts order by their bytes. Tags are ascending and without repeats.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Value {
    Null,
    Int(i64),
    Bool(bool),
    Text(String),
    Tags(Vec<String>),
}

impl Value {
    /// Whether a field of this type can hold the value.
    pub fn fits(&self, kind: FieldType) -> bool {
        match self {
            Value::Null => true,
            Value::Int(_) => kind == FieldType::Int,
            Value::Bool(_) => kind == FieldType::Bool,
            Value::Text(_) => kind == FieldType::Text,
            Value::Tags(_) => kind == FieldType::Tags,
        }
    }

    pub fn encode(&self, out: &mut Encoder) {
        match self {
            Value::Null => out.u8(0),
            Value::Int(number) => {
                out.u8(1);
                out.zigzag(*number);
            }
            Value::Bool(flag) => out.u8(2 + u8::from(*flag)),
            Value::Text(text) => {
                out.u8(4);
                out.string(text);
            }
            Value::Tags(tags) => {
                out.u8(5);
                out.varint(tags.len() as u64);
                for tag in tags {
                    out.string(tag);
                }
            }
        }
    }

    pub fn decode(input: &mut Decoder) -> Result<Value> {
        Ok(match input.u8()? {
            0 => Value::Null,
            1 => Value::Int(input.zigzag()?),
            2 => Value::Bool(false),
            3 => Value::Bool(true),
            4 => Value::Text(input.string()?.to_string()),
            5 => {
                let count = input.count()?;
                let tags = (0..count)
                    .map(|_| Ok(input.string()?.to_string()))
                    .collect::<Result<Vec<_>>>()?;
                if !tags.is_sorted_by(|a, b| a < b) {
                    return Err(Fault::Corrupt);
                }
                Value::Tags(tags)
            }
            _ => return Err(Fault::Corrupt),
        })
    }
}

impl Value {
    /// Appends the text form.
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Value::Null => out.extend_from_slice(b"null"),
            Value::Int(number) => write_int(*number, out),
            Value::Bool(true) => out.extend_from_slice(b"true"),
            Value::Bool(false) => out.extend_from_slice(b"false"),
            Value::Text(text) => write_quoted(text, out),
            Value::Tags(tags) => {
                out.push(b'[');
                for (i, tag) in tags.iter().enumerate() {
                    if i > 0 {
                        out.extend_from_slice(b", ");
                    }
                    write_quoted(tag, out);
                }
                out.push(b']');
            }
        }
    }
}

fn write_quoted(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for byte in text.bytes() {
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\t' => out.extend_from_slice(b"\\t"),
            _ => out.push(byte),
        }
    }
    out.push(b'"');
}
