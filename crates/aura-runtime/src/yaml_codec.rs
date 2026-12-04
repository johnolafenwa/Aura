//! The YAML reader bridge and JSON-value stream writer.

use std::collections::HashSet;
use std::fmt::{self, Write};

use aura_format_codecs::yaml::{self, DocumentValue};

use crate::json_codec::{JsonValue, MAX_JSON_DEPTH, MAX_JSON_OUTPUT_BYTES, MAX_JSON_VALUE_NODES};

pub use aura_format_codecs::yaml::{YamlError, YamlErrorKind};

type Result<T> = std::result::Result<T, YamlError>;

pub fn load_all(source: &str) -> Result<Vec<JsonValue>> {
    yaml::load_all(source).map(|documents| documents.into_iter().map(JsonValue::from).collect())
}

impl From<DocumentValue> for JsonValue {
    fn from(value: DocumentValue) -> Self {
        match value {
            DocumentValue::Null => Self::Null,
            DocumentValue::Bool(value) => Self::Bool(value),
            DocumentValue::Int(value) => Self::Int(value),
            DocumentValue::Float(value) => Self::Float(value),
            DocumentValue::String(value) => Self::String(value),
            DocumentValue::Array(values) => {
                Self::Array(values.into_iter().map(Self::from).collect())
            }
            DocumentValue::Object(values) => Self::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, Self::from(value)))
                    .collect(),
            ),
        }
    }
}

fn error(kind: YamlErrorKind, message: &str) -> YamlError {
    YamlError {
        kind,
        line: 0,
        column: 0,
        message: message.into(),
    }
}

fn check_depth(depth: usize) -> Result<()> {
    if depth > MAX_JSON_DEPTH {
        Err(error(YamlErrorKind::Limit, "nesting limit exceeded"))
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct Budget {
    nodes: usize,
}

impl Budget {
    fn charge(&mut self) -> Result<()> {
        self.nodes += 1;
        if self.nodes > MAX_JSON_VALUE_NODES {
            Err(error(
                YamlErrorKind::Limit,
                "document stream exceeds its node or text limit",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct Output {
    text: String,
}

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > MAX_JSON_OUTPUT_BYTES - self.text.len() {
            return Err(fmt::Error);
        }
        self.text.push_str(text);
        Ok(())
    }
}

fn write_string(output: &mut Output, text: &str) -> fmt::Result {
    output.write_char('"')?;
    for character in text.chars() {
        match character {
            '\\' => output.write_str("\\\\")?,
            '"' => output.write_str("\\\"")?,
            '\n' => output.write_str("\\n")?,
            '\r' => output.write_str("\\r")?,
            '\t' => output.write_str("\\t")?,
            '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}' => {
                write!(output, "\\u{:04x}", u32::from(character))?;
            }
            character if character.is_control() => {
                write!(output, "\\u{:04x}", u32::from(character))?
            }
            character => output.write_char(character)?,
        }
    }
    output.write_char('"')
}

fn write_value(
    output: &mut Output,
    value: &JsonValue,
    depth: usize,
    budget: &mut Budget,
) -> Result<()> {
    let write_error = |_| {
        error(
            YamlErrorKind::Limit,
            "output exceeds the serialization limit",
        )
    };
    budget.charge()?;
    match value {
        JsonValue::Null => output.write_str("null"),
        JsonValue::Bool(value) => write!(output, "{value}"),
        JsonValue::Int(value) => write!(output, "{value}"),
        JsonValue::Float(value) if value.is_nan() => output.write_str(".nan"),
        JsonValue::Float(value) if *value == f64::INFINITY => output.write_str(".inf"),
        JsonValue::Float(value) if *value == f64::NEG_INFINITY => output.write_str("-.inf"),
        JsonValue::Float(value) => write!(output, "{value:?}"),
        JsonValue::String(value) => write_string(output, value),
        JsonValue::Array(values) => {
            check_depth(depth)?;
            output.write_char('[').map_err(write_error)?;
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.write_str(", ").map_err(write_error)?;
                }
                write_value(output, value, depth + 1, budget)?;
            }
            output.write_char(']')
        }
        JsonValue::Object(entries) => {
            check_depth(depth)?;
            output.write_char('{').map_err(write_error)?;
            let mut keys = HashSet::new();
            for (index, (key, value)) in entries.iter().enumerate() {
                budget.charge()?;
                if !keys.insert(key) {
                    return Err(error(YamlErrorKind::Shape, "duplicate mapping key"));
                }
                if index > 0 {
                    output.write_str(", ").map_err(write_error)?;
                }
                write_string(output, key).map_err(write_error)?;
                output.write_str(": ").map_err(write_error)?;
                write_value(output, value, depth + 1, budget)?;
            }
            output.write_char('}')
        }
    }
    .map_err(write_error)
}

#[derive(Default)]
pub(crate) struct Encoder {
    output: Output,
    budget: Budget,
}

impl Encoder {
    pub(crate) fn document(&mut self, document: &JsonValue) -> Result<()> {
        let write_error = |_| {
            error(
                YamlErrorKind::Limit,
                "output exceeds the serialization limit",
            )
        };
        self.output.write_str("---\n").map_err(write_error)?;
        write_value(&mut self.output, document, 1, &mut self.budget)?;
        self.output.write_char('\n').map_err(write_error)
    }

    pub(crate) fn finish(self) -> String {
        self.output.text
    }
}

/// Write a YAML stream with a document marker before each value.
pub fn dump_all(documents: &[JsonValue]) -> Result<String> {
    let mut encoder = Encoder::default();
    for document in documents {
        encoder.document(document)?;
    }
    Ok(encoder.finish())
}

#[cfg(test)]
#[path = "yaml_codec_tests.rs"]
mod tests;
