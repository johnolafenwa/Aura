//! A bounded YAML 1.2 core codec over the JSON value shapes.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};

const MAX_DEPTH: usize = 128;
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
const MAX_VALUE_NODES: usize = 262_144;

/// A YAML value in the JSON data model.
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<DocumentValue>),
    Object(Vec<(String, DocumentValue)>),
}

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
    Scalar(DocumentValue),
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
            Node::Scalar(DocumentValue::String(text)) => text.len(),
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

    fn expand(&self, edge: Edge, depth: usize, budget: &mut Budget) -> Result<DocumentValue> {
        let node = &self.nodes[edge.node];
        let mark = Some(edge.mark);
        let bytes = match node {
            Node::Scalar(DocumentValue::String(text)) => text.len(),
            _ => 0,
        };
        budget.charge(bytes, mark)?;
        Ok(match node {
            Node::Scalar(value) => value.clone(),
            Node::Sequence(items) => {
                check_depth(depth, mark)?;
                DocumentValue::Array(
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
                    let Node::Scalar(DocumentValue::String(name)) = &self.nodes[key.node] else {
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
                DocumentValue::Object(entries)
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
        if self.nodes > MAX_VALUE_NODES || self.bytes > MAX_INPUT_BYTES {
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
    if depth > MAX_DEPTH {
        return Err(YamlError::new(
            YamlErrorKind::Limit,
            mark,
            "nesting limit exceeded",
        ));
    }
    Ok(())
}

/// Read every document in a UTF-8 YAML stream.
pub fn load_all(source: &str) -> Result<Vec<DocumentValue>> {
    if source.len() > MAX_INPUT_BYTES {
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
) -> Result<DocumentValue> {
    let tag = core_tag(tag, mark)?;
    if matches!(tag, Some("str" | "!")) || tag.is_none() && style != ScalarStyle::Plain {
        return Ok(DocumentValue::String(text.into_owned()));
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
            Some(DocumentValue::Null)
        }
        "true" | "True" | "TRUE" if matches!(tag, None | Some("bool")) => {
            Some(DocumentValue::Bool(true))
        }
        "false" | "False" | "FALSE" if matches!(tag, None | Some("bool")) => {
            Some(DocumentValue::Bool(false))
        }
        _ => None,
    };
    if let Some(value) = scope {
        return Ok(value);
    }

    if matches!(tag, None | Some("int")) {
        if let Some((digits, radix)) = integer_parts(&text) {
            return i64::from_str_radix(digits, radix)
                .map(DocumentValue::Int)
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
            return Ok(DocumentValue::Float(value));
        }
        if float_syntax(&text) {
            return text
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(DocumentValue::Float)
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
        Ok(DocumentValue::String(text.into_owned()))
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

#[cfg(test)]
#[path = "yaml_codec_tests.rs"]
mod tests;
