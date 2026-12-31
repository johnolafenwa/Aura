//! Payload values and their types.

use std::fmt;

use crate::bytes::{Decoder, Encoder};
use crate::error::{Fault, Result};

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
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Null => f.write_str("null"),
            Value::Int(number) => write!(f, "{number}"),
            Value::Bool(flag) => write!(f, "{flag}"),
            Value::Text(text) => write_quoted(f, text),
            Value::Tags(tags) => {
                f.write_str("[")?;
                for (i, tag) in tags.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write_quoted(f, tag)?;
                }
                f.write_str("]")
            }
        }
    }
}

fn write_quoted(f: &mut fmt::Formatter, text: &str) -> fmt::Result {
    use fmt::Write;
    f.write_char('"')?;
    for c in text.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\t' => f.write_str("\\t")?,
            _ => f.write_char(c)?,
        }
    }
    f.write_char('"')
}
