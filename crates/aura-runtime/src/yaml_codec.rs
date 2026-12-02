//! A bounded YAML 1.2 core codec over the JSON value shapes.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write};

use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};

use crate::json_codec::{
    JsonValue, MAX_JSON_DEPTH, MAX_JSON_INPUT_BYTES, MAX_JSON_OUTPUT_BYTES, MAX_JSON_VALUE_NODES,
};

/// The category of a YAML document or stream error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum YamlErrorKind {
    Syntax,
    Alias,
    Tag,
    Shape,
    Number,
    Limit,
}

/// A YAML codec error with one-based coordinates when input has a position.
#[derive(Debug)]
pub struct YamlError {
    pub kind: YamlErrorKind,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl YamlError {
    fn new(kind: YamlErrorKind, mark: Option<Marker>, message: impl Into<String>) -> Self {
        Self {
            kind,
            line: mark.map_or(0, |mark| mark.line()),
            column: mark.map_or(0, |mark| mark.col() + 1),
            message: message.into(),
        }
    }
}

impl fmt::Display for YamlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(formatter, "YAML: {}", self.message)
        } else {
            write!(
                formatter,
                "YAML at {}:{}: {}",
                self.line, self.column, self.message
            )
        }
    }
}

impl std::error::Error for YamlError {}

type Result<T> = std::result::Result<T, YamlError>;

#[derive(Clone, Copy)]
struct Edge {
    node: usize,
    mark: Marker,
}

enum Node {
    Scalar(JsonValue),
    Sequence(Vec<Edge>),
    Mapping(Vec<Edge>),
}

enum Collection {
    Sequence,
    Mapping,
}

struct Frame {
    kind: Collection,
    anchor: usize,
    mark: Marker,
    items: Vec<Edge>,
}

#[derive(Default)]
struct Document {
    root: Option<Edge>,
    frames: Vec<Frame>,
    nodes: Vec<Node>,
    anchors: HashMap<usize, usize>,
}

impl Document {
    fn add_node(
        &mut self,
        node: Node,
        anchor: usize,
        mark: Marker,
        budget: &mut Budget,
    ) -> Result<()> {
        let length = match &node {
            Node::Scalar(JsonValue::String(text)) => text.len(),
            _ => 0,
        };
        budget.charge(length, Some(mark))?;
        let index = self.nodes.len();
        self.nodes.push(node);
        if anchor != 0 {
            self.anchors.insert(anchor, index);
        }
        self.add_edge(Edge { node: index, mark })
    }

    fn add_edge(&mut self, edge: Edge) -> Result<()> {
        if let Some(frame) = self.frames.last_mut() {
            frame.items.push(edge);
        } else if self.root.replace(edge).is_some() {
            return Err(YamlError::new(
                YamlErrorKind::Syntax,
                Some(edge.mark),
                "multiple roots in one document",
            ));
        }
        Ok(())
    }

    fn open(
        &mut self,
        kind: Collection,
        anchor: usize,
        tag: Option<&Tag>,
        mark: Marker,
    ) -> Result<()> {
        let expected = match kind {
            Collection::Sequence => "seq",
            Collection::Mapping => "map",
        };
        if core_tag(tag, mark)?.is_some_and(|tag| tag != expected && tag != "!") {
            return Err(YamlError::new(
                YamlErrorKind::Tag,
                Some(mark),
                "tag does not match the collection",
            ));
        }
        check_depth(self.frames.len() + 1, Some(mark))?;
        self.frames.push(Frame {
            kind,
            anchor,
            mark,
            items: Vec::new(),
        });
        Ok(())
    }

    fn close(&mut self, mark: Marker, budget: &mut Budget) -> Result<()> {
        let frame = self.frames.pop().ok_or_else(|| {
            YamlError::new(
                YamlErrorKind::Syntax,
                Some(mark),
                "unexpected end of collection",
            )
        })?;
        let node = match frame.kind {
            Collection::Sequence => Node::Sequence(frame.items),
            Collection::Mapping => Node::Mapping(frame.items),
        };
        self.add_node(node, frame.anchor, frame.mark, budget)
    }

    fn expand(&self, edge: Edge, depth: usize, budget: &mut Budget) -> Result<JsonValue> {
        let node = &self.nodes[edge.node];
        let mark = Some(edge.mark);
        let bytes = match node {
            Node::Scalar(JsonValue::String(text)) => text.len(),
            _ => 0,
        };
        budget.charge(bytes, mark)?;
        Ok(match node {
            Node::Scalar(value) => value.clone(),
            Node::Sequence(items) => {
                check_depth(depth, mark)?;
                JsonValue::Array(
                    items
                        .iter()
                        .map(|item| self.expand(*item, depth + 1, budget))
                        .collect::<Result<_>>()?,
                )
            }
            Node::Mapping(items) => {
                check_depth(depth, mark)?;
                let mut names = HashSet::new();
                let mut entries = Vec::new();
                let mut pairs = items.chunks_exact(2);
                for pair in &mut pairs {
                    let [key, value] = [pair[0], pair[1]];
                    let Node::Scalar(JsonValue::String(name)) = &self.nodes[key.node] else {
                        return Err(YamlError::new(
                            YamlErrorKind::Shape,
                            Some(key.mark),
                            "mapping keys must be strings",
                        ));
                    };
                    budget.charge(name.len(), Some(key.mark))?;
                    if !names.insert(name.as_str()) {
                        return Err(YamlError::new(
                            YamlErrorKind::Shape,
                            Some(key.mark),
                            "duplicate mapping key",
                        ));
                    }
                    entries.push((name.clone(), self.expand(value, depth + 1, budget)?));
                }
                if !pairs.remainder().is_empty() {
                    return Err(YamlError::new(
                        YamlErrorKind::Syntax,
                        mark,
                        "mapping entry has no value",
                    ));
                }
                JsonValue::Object(entries)
            }
        })
    }
}

#[derive(Default)]
struct Budget {
    nodes: usize,
    bytes: usize,
}

impl Budget {
    fn charge(&mut self, bytes: usize, mark: Option<Marker>) -> Result<()> {
        self.nodes += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.nodes > MAX_JSON_VALUE_NODES || self.bytes > MAX_JSON_INPUT_BYTES {
            return Err(YamlError::new(
                YamlErrorKind::Limit,
                mark,
                "document stream exceeds its node or text limit",
            ));
        }
        Ok(())
    }
}

fn check_depth(depth: usize, mark: Option<Marker>) -> Result<()> {
    if depth > MAX_JSON_DEPTH {
        return Err(YamlError::new(
            YamlErrorKind::Limit,
            mark,
            "nesting limit exceeded",
        ));
    }
    Ok(())
}

/// Read every document in a UTF-8 YAML stream.
pub fn load_all(source: &str) -> Result<Vec<JsonValue>> {
    if source.len() > MAX_JSON_INPUT_BYTES {
        return Err(YamlError::new(
            YamlErrorKind::Limit,
            None,
            "source exceeds the input limit",
        ));
    }

    let mut document = Document::default();
    let mut parsed = Budget::default();
    let mut expanded = Budget::default();
    let mut documents = Vec::new();
    for parsed_event in Parser::new_from_str(source) {
        let (event, span) = parsed_event.map_err(|error| {
            let kind = if error.info().contains("unknown anchor") {
                YamlErrorKind::Alias
            } else {
                YamlErrorKind::Syntax
            };
            YamlError::new(kind, Some(*error.marker()), error.info())
        })?;
        let mark = span.start;
        match event {
            Event::StreamStart => {}
            Event::StreamEnd => break,
            Event::DocumentStart(_) => document = Document::default(),
            Event::DocumentEnd => {
                let root = document.root.ok_or_else(|| {
                    YamlError::new(YamlErrorKind::Syntax, Some(mark), "missing document root")
                })?;
                documents.push(document.expand(root, 1, &mut expanded)?);
            }
            Event::Scalar(value, style, anchor, tag) => {
                let value = parse_scalar(value, style, tag.as_deref(), mark)?;
                document.add_node(Node::Scalar(value), anchor, mark, &mut parsed)?;
            }
            Event::Alias(anchor) => {
                parsed.charge(0, Some(mark))?;
                let node = *document.anchors.get(&anchor).ok_or_else(|| {
                    YamlError::new(
                        YamlErrorKind::Alias,
                        Some(mark),
                        "alias refers to an unfinished or absent anchor",
                    )
                })?;
                document.add_edge(Edge { node, mark })?;
            }
            Event::SequenceStart(anchor, tag) => {
                document.open(Collection::Sequence, anchor, tag.as_deref(), mark)?
            }
            Event::MappingStart(anchor, tag) => {
                document.open(Collection::Mapping, anchor, tag.as_deref(), mark)?
            }
            Event::SequenceEnd | Event::MappingEnd => document.close(mark, &mut parsed)?,
            Event::Nothing => {
                return Err(YamlError::new(
                    YamlErrorKind::Syntax,
                    Some(mark),
                    "unexpected parser event",
                ))
            }
        }
    }
    Ok(documents)
}

fn core_tag(tag: Option<&Tag>, mark: Marker) -> Result<Option<&str>> {
    match tag {
        None => Ok(None),
        Some(tag) if tag.is_yaml_core_schema() => Ok(Some(&tag.suffix)),
        Some(tag) if tag.handle == "!" && tag.suffix.is_empty() => Ok(Some("!")),
        _ => Err(YamlError::new(
            YamlErrorKind::Tag,
            Some(mark),
            "unsupported YAML tag",
        )),
    }
}

fn parse_scalar(
    text: Cow<'_, str>,
    style: ScalarStyle,
    tag: Option<&Tag>,
    mark: Marker,
) -> Result<JsonValue> {
    let tag = core_tag(tag, mark)?;
    if matches!(tag, Some("str" | "!")) || tag.is_none() && style != ScalarStyle::Plain {
        return Ok(JsonValue::String(text.into_owned()));
    }

    let number = || {
        YamlError::new(
            YamlErrorKind::Number,
            Some(mark),
            "number is outside the supported range",
        )
    };
    let scope = match text.as_ref() {
        "" | "~" | "null" | "Null" | "NULL" if matches!(tag, None | Some("null")) => {
            Some(JsonValue::Null)
        }
        "true" | "True" | "TRUE" if matches!(tag, None | Some("bool")) => {
            Some(JsonValue::Bool(true))
        }
        "false" | "False" | "FALSE" if matches!(tag, None | Some("bool")) => {
            Some(JsonValue::Bool(false))
        }
        _ => None,
    };
    if let Some(value) = scope {
        return Ok(value);
    }

    if matches!(tag, None | Some("int")) {
        if let Some((digits, radix)) = integer_parts(&text) {
            return i64::from_str_radix(digits, radix)
                .map(JsonValue::Int)
                .map_err(|_| number());
        }
    }
    if matches!(tag, None | Some("float")) {
        let special = match text.as_ref() {
            ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => Some(f64::INFINITY),
            "-.inf" | "-.Inf" | "-.INF" => Some(f64::NEG_INFINITY),
            ".nan" | ".NaN" | ".NAN" => Some(f64::NAN),
            _ => None,
        };
        if let Some(value) = special {
            return Ok(JsonValue::Float(value));
        }
        if float_syntax(&text) {
            return text
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(JsonValue::Float)
                .ok_or_else(number);
        }
    }
    if tag.is_some() {
        Err(YamlError::new(
            YamlErrorKind::Tag,
            Some(mark),
            "tag does not match the scalar",
        ))
    } else {
        Ok(JsonValue::String(text.into_owned()))
    }
}

fn without_sign(text: &str) -> &str {
    text.strip_prefix(['+', '-']).unwrap_or(text)
}

fn decimal_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn integer_parts(text: &str) -> Option<(&str, u32)> {
    if decimal_digits(without_sign(text)) {
        return Some((text, 10));
    }
    if let Some(digits) = text.strip_prefix("0o") {
        return (!digits.is_empty() && digits.bytes().all(|byte| matches!(byte, b'0'..=b'7')))
            .then_some((digits, 8));
    }
    let digits = text.strip_prefix("0x")?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some((digits, 16))
}

fn float_syntax(text: &str) -> bool {
    let mantissa = match without_sign(text).split_once(['e', 'E']) {
        Some((mantissa, exponent)) if decimal_digits(without_sign(exponent)) => mantissa,
        Some(_) => return false,
        None => without_sign(text),
    };
    match mantissa.split_once('.') {
        Some(("", fraction)) => decimal_digits(fraction),
        Some((whole, fraction)) => {
            decimal_digits(whole) && (fraction.is_empty() || decimal_digits(fraction))
        }
        None => decimal_digits(mantissa),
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
        YamlError::new(
            YamlErrorKind::Limit,
            None,
            "output exceeds the serialization limit",
        )
    };
    budget.charge(0, None)?;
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
            check_depth(depth, None)?;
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
            check_depth(depth, None)?;
            output.write_char('{').map_err(write_error)?;
            let mut keys = HashSet::new();
            for (index, (key, value)) in entries.iter().enumerate() {
                budget.charge(0, None)?;
                if !keys.insert(key) {
                    return Err(YamlError::new(
                        YamlErrorKind::Shape,
                        None,
                        "duplicate mapping key",
                    ));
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
            YamlError::new(
                YamlErrorKind::Limit,
                None,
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
