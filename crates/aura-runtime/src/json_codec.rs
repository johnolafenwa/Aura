use std::collections::{HashMap, TryReserveError};
use std::fmt;
use std::io;

#[cfg(test)]
use std::cell::Cell;

use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::ser::{CompactFormatter, Formatter};

pub const MAX_JSON_INPUT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_JSON_OUTPUT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 128;
pub const MAX_JSON_INDENT: i64 = 16;
pub const MAX_JSON_VALUE_NODES: usize = 262_144;

#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum JsonCodecError {
    Syntax {
        message: String,
        line: usize,
        column: usize,
        offset: usize,
    },
    NumberOutOfRange {
        line: usize,
        column: usize,
        offset: usize,
    },
    NestingTooDeep {
        limit: usize,
        line: usize,
        column: usize,
        offset: usize,
    },
    InputTooLarge {
        actual_bytes: u64,
        limit_bytes: u64,
    },
    InvalidIndent {
        indent: i64,
        maximum: i64,
    },
    NonFiniteNumber,
    OutputTooLarge {
        limit_bytes: u64,
    },
    MaterializationTooLarge {
        limit: usize,
    },
    AllocationFailed,
}

impl fmt::Display for JsonCodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax {
                message,
                line,
                column,
                ..
            } => write!(formatter, "JSON syntax error at {line}:{column}: {message}"),
            Self::NumberOutOfRange { line, column, .. } => {
                write!(
                    formatter,
                    "JSON number at {line}:{column} is outside float64 range"
                )
            }
            Self::NestingTooDeep {
                limit,
                line,
                column,
                ..
            } if *line > 0 => write!(
                formatter,
                "JSON nesting at {line}:{column} exceeds the maximum depth of {limit}"
            ),
            Self::NestingTooDeep { limit, .. } => {
                write!(formatter, "JSON value exceeds the maximum depth of {limit}")
            }
            Self::InputTooLarge {
                actual_bytes,
                limit_bytes,
            } => write!(
                formatter,
                "JSON input is {actual_bytes} bytes, exceeding the {limit_bytes}-byte limit"
            ),
            Self::InvalidIndent { indent, maximum } => write!(
                formatter,
                "JSON indent must be between 0 and {maximum}, found {indent}"
            ),
            Self::NonFiniteNumber => {
                formatter.write_str("JSON cannot encode NaN or an infinite float")
            }
            Self::OutputTooLarge { limit_bytes } => {
                write!(
                    formatter,
                    "JSON output exceeds the {limit_bytes}-byte limit"
                )
            }
            Self::MaterializationTooLarge { limit } => {
                write!(
                    formatter,
                    "JSON value exceeds the maximum materialized node count of {limit}"
                )
            }
            Self::AllocationFailed => {
                formatter.write_str("memory allocation failed while processing JSON")
            }
        }
    }
}

impl std::error::Error for JsonCodecError {}

pub fn check_input_len(length: usize) -> Result<(), JsonCodecError> {
    if length <= MAX_JSON_INPUT_BYTES {
        Ok(())
    } else {
        Err(JsonCodecError::InputTooLarge {
            actual_bytes: length as u64,
            limit_bytes: MAX_JSON_INPUT_BYTES as u64,
        })
    }
}

/// `text.try_reserve(added)`, with its test made inline: a text that
/// already has room for `added` more bytes, as nearly every push into a
/// growing output finds, makes no call. Otherwise it reserves exactly as
/// `try_reserve` does.
#[inline(always)]
pub(crate) fn reserve_text(
    text: &mut String,
    added: usize,
) -> Result<(), std::collections::TryReserveError> {
    if text.capacity() - text.len() >= added {
        return Ok(());
    }
    reserve_text_slowly(text, added)
}

#[inline(never)]
fn reserve_text_slowly(
    text: &mut String,
    added: usize,
) -> Result<(), std::collections::TryReserveError> {
    text.try_reserve(added)
}

/// [`reserve_text`] for a vector.
#[inline(always)]
pub(crate) fn reserve_items<T>(
    items: &mut Vec<T>,
    added: usize,
) -> Result<(), std::collections::TryReserveError> {
    if items.capacity() - items.len() >= added {
        return Ok(());
    }
    items.try_reserve(added)
}

pub fn check_output_len(current: usize, added: usize) -> Result<(), JsonCodecError> {
    match current.checked_add(added) {
        Some(total)
            if crate::builtin_limit::fits(total as u64) && total <= MAX_JSON_OUTPUT_BYTES =>
        {
            Ok(())
        }
        _ => Err(JsonCodecError::OutputTooLarge {
            limit_bytes: MAX_JSON_OUTPUT_BYTES as u64,
        }),
    }
}

pub fn parse(source: &str) -> Result<JsonValue, JsonCodecError> {
    parse_into(source)
}

/// A tree a parse builds: [`JsonValue`], or a value of the runtime's
/// `json.Value`, which a parse then builds without a second pass.
pub trait JsonTree: Sized {
    type Object;

    fn null() -> Self;
    fn boolean(value: bool) -> Self;
    fn int(value: i64) -> Self;
    fn float(value: f64) -> Self;
    fn string(value: &str) -> Result<Self, TryReserveError>;
    fn array(values: Vec<Self>) -> Self;
    fn object_with_capacity(capacity: usize) -> Result<Self::Object, TryReserveError>;
    /// Adds an entry. A repeated key keeps its first place and takes the
    /// later value.
    fn object_insert(
        object: &mut Self::Object,
        key: String,
        value: Self,
    ) -> Result<(), TryReserveError>;
    fn object(object: Self::Object) -> Self;
    /// `object_insert` with a key the tree copies from `key`.
    fn object_insert_str(
        object: &mut Self::Object,
        key: &str,
        value: Self,
    ) -> Result<(), TryReserveError> {
        Self::object_insert(object, try_owned_string(key)?, value)
    }
}

impl JsonTree for JsonValue {
    type Object = ObjectBuilder;

    fn null() -> Self {
        Self::Null
    }

    fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }

    fn int(value: i64) -> Self {
        Self::Int(value)
    }

    fn float(value: f64) -> Self {
        Self::Float(value)
    }

    fn string(value: &str) -> Result<Self, TryReserveError> {
        try_owned_string(value).map(Self::String)
    }

    fn array(values: Vec<Self>) -> Self {
        Self::Array(values)
    }

    fn object_with_capacity(capacity: usize) -> Result<ObjectBuilder, TryReserveError> {
        ObjectBuilder::try_with_capacity(capacity)
    }

    fn object_insert(
        object: &mut ObjectBuilder,
        key: String,
        value: Self,
    ) -> Result<(), TryReserveError> {
        object.insert(key, value)
    }

    fn object(object: ObjectBuilder) -> Self {
        Self::Object(object.finish())
    }
}

/// Parses `source` into a `T`. A source that fails is checked again in the
/// order the errors rank: nesting, then syntax, then number ranges, then
/// what building the tree reported. A source that parses needs no check
/// but the nesting one, which bounds the parser's recursion.
pub fn parse_into<T: JsonTree>(source: &str) -> Result<T, JsonCodecError> {
    check_input_len(source.len())?;
    if let Some(value) = FastJsonParser::<T>::parse(source, MAX_JSON_DEPTH) {
        return Ok(value);
    }
    parse_with_serde(source)
}

/// [`parse_into`] for a source that may nest at most `limit` levels, or
/// `None`, having built nothing, when an array or object in `source`
/// opens deeper than that (see [`nesting_at_most`]). A source that parses
/// is not scanned for its nesting first: the parse itself saw every level.
pub fn parse_into_within_depth<T: JsonTree>(
    source: &str,
    limit: usize,
) -> Option<Result<T, JsonCodecError>> {
    if let Err(error) = check_input_len(source.len()) {
        return nesting_at_most(source, limit).then_some(Err(error));
    }
    if let Some(value) = FastJsonParser::<T>::parse(source, limit.min(MAX_JSON_DEPTH)) {
        return Some(Ok(value));
    }
    if !nesting_at_most(source, limit) {
        return None;
    }
    Some(parse_with_serde(source))
}

/// `parse_into` through serde, which also ranks the errors.
fn parse_with_serde<T: JsonTree>(source: &str) -> Result<T, JsonCodecError> {
    validate_source_depth(source)?;

    let mut deserializer = serde_json::Deserializer::from_str(source);
    deserializer.disable_recursion_limit();
    let mut budget = JsonMaterializationBudget::new();
    JsonValueSeed::<T> {
        budget: &mut budget,
        tree: std::marker::PhantomData,
    }
    .deserialize(&mut deserializer)
    .and_then(|value| {
        deserializer.end()?;
        Ok(value)
    })
    .map_err(|error| {
        validate_syntax(source)
            .and_then(|()| validate_number_ranges(source))
            .map_or_else(|ranked| ranked, |()| deserialize_error(source, error))
    })
}

/// A single pass over valid JSON that builds the tree as it reads, with
/// the depth and size limits checked on the way. It gives up, returning
/// `None`, at anything it does not take as plainly valid, and the serde
/// path then parses the source and ranks the error, so the two agree on
/// every source this one accepts: numbers go through `classify_number`
/// and objects through `JsonTree::object_insert`, as serde's do.
struct FastJsonParser<'a, T> {
    bytes: &'a [u8],
    source: &'a str,
    index: usize,
    nodes: usize,
    /// The deepest an array or object may open.
    max_depth: usize,
    /// The items of every array still open, innermost last, so each array
    /// is built once at its final size.
    items: Vec<T>,
    /// The entries of every object still open, innermost last, so each
    /// object is built once at its final size.
    entries: Vec<(std::borrow::Cow<'a, str>, T)>,
}

impl<'a, T: JsonTree> FastJsonParser<'a, T> {
    fn parse(source: &'a str, max_depth: usize) -> Option<T> {
        let mut parser = Self {
            bytes: source.as_bytes(),
            source,
            index: 0,
            nodes: 0,
            max_depth,
            items: Vec::new(),
            entries: Vec::new(),
        };
        let value = parser.value(0)?;
        parser.skip_whitespace();
        (parser.index == parser.bytes.len()).then_some(value)
    }

    fn skip_whitespace(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.index) {
            self.index += 1;
        }
    }

    fn literal(&mut self, text: &[u8]) -> Option<()> {
        let end = self.index.checked_add(text.len())?;
        (self.bytes.get(self.index..end)? == text).then(|| self.index = end)
    }

    fn value(&mut self, depth: usize) -> Option<T> {
        self.nodes += 1;
        if self.nodes > MAX_JSON_VALUE_NODES || !crate::builtin_limit::fits(self.nodes as u64 * 16)
        {
            return None;
        }
        self.skip_whitespace();
        match *self.bytes.get(self.index)? {
            b'{' => self.object(depth + 1),
            b'[' => self.array(depth + 1),
            b'"' => {
                let text = self.string()?;
                T::string(&text).ok()
            }
            b't' => self.literal(b"true").map(|()| T::boolean(true)),
            b'f' => self.literal(b"false").map(|()| T::boolean(false)),
            b'n' => self.literal(b"null").map(|()| T::null()),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn array(&mut self, depth: usize) -> Option<T> {
        if depth > self.max_depth {
            return None;
        }
        self.index += 1;
        self.skip_whitespace();
        if self.bytes.get(self.index) == Some(&b']') {
            self.index += 1;
            return Some(T::array(Vec::new()));
        }
        let base = self.items.len();
        loop {
            let value = self.value(depth)?;
            try_push(&mut self.items, value).ok()?;
            self.skip_whitespace();
            match *self.bytes.get(self.index)? {
                b',' => self.index += 1,
                b']' => {
                    self.index += 1;
                    let mut values = try_vec_with_capacity(self.items.len() - base).ok()?;
                    values.extend(self.items.drain(base..));
                    return Some(T::array(values));
                }
                _ => return None,
            }
        }
    }

    fn object(&mut self, depth: usize) -> Option<T> {
        if depth > self.max_depth {
            return None;
        }
        self.index += 1;
        self.skip_whitespace();
        if self.bytes.get(self.index) == Some(&b'}') {
            self.index += 1;
            return Some(T::object(T::object_with_capacity(0).ok()?));
        }
        let base = self.entries.len();
        loop {
            self.skip_whitespace();
            if self.bytes.get(self.index) != Some(&b'"') {
                return None;
            }
            let key = self.string()?;
            self.skip_whitespace();
            if self.bytes.get(self.index) != Some(&b':') {
                return None;
            }
            self.index += 1;
            let value = self.value(depth)?;
            try_push(&mut self.entries, (key, value)).ok()?;
            self.skip_whitespace();
            match *self.bytes.get(self.index)? {
                b',' => self.index += 1,
                b'}' => {
                    self.index += 1;
                    let mut object = T::object_with_capacity(self.entries.len() - base).ok()?;
                    for (key, value) in self.entries.drain(base..) {
                        T::object_insert_str(&mut object, &key, value).ok()?;
                    }
                    return Some(T::object(object));
                }
                _ => return None,
            }
        }
    }

    /// The text of the string that opens at `index`, unescaped: a slice of
    /// the source when it holds no escape.
    fn string(&mut self) -> Option<std::borrow::Cow<'a, str>> {
        self.index += 1;
        let start = self.index;
        loop {
            match *self.bytes.get(self.index)? {
                b'"' => {
                    let text = &self.source[start..self.index];
                    self.index += 1;
                    return Some(std::borrow::Cow::Borrowed(text));
                }
                b'\\' => break,
                0..=0x1f => return None,
                _ => self.index += 1,
            }
        }
        let mut text = try_owned_string(&self.source[start..self.index]).ok()?;
        loop {
            let run = self.index;
            while let Some(&byte) = self.bytes.get(self.index) {
                if byte == b'"' || byte == b'\\' || byte < 0x20 {
                    break;
                }
                self.index += 1;
            }
            reserve_text(&mut text, self.index - run).ok()?;
            text.push_str(&self.source[run..self.index]);
            match *self.bytes.get(self.index)? {
                b'"' => {
                    self.index += 1;
                    return Some(std::borrow::Cow::Owned(text));
                }
                b'\\' => {
                    let escaped = match *self.bytes.get(self.index + 1)? {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            self.index += 2;
                            let first = self.hex4()?;
                            let code = match first {
                                0xd800..=0xdbff => {
                                    self.literal(b"\\u")?;
                                    let second = self.hex4()?;
                                    if !(0xdc00..=0xdfff).contains(&second) {
                                        return None;
                                    }
                                    0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                                }
                                0xdc00..=0xdfff => return None,
                                code => code,
                            };
                            reserve_text(&mut text, 4).ok()?;
                            text.push(char::from_u32(code)?);
                            continue;
                        }
                        _ => return None,
                    };
                    self.index += 2;
                    reserve_text(&mut text, 1).ok()?;
                    text.push(escaped);
                }
                _ => return None,
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.bytes.get(self.index..self.index.checked_add(4)?)?;
        let mut code = 0u32;
        for &digit in digits {
            code = code * 16 + char::from(digit).to_digit(16)?;
        }
        self.index += 4;
        Some(code)
    }

    /// A number as JSON spells it, classified as serde's lexemes are.
    fn number(&mut self) -> Option<T> {
        let start = self.index;
        if self.bytes.get(self.index) == Some(&b'-') {
            self.index += 1;
        }
        match *self.bytes.get(self.index)? {
            b'0' => self.index += 1,
            b'1'..=b'9' => self.digits(),
            _ => return None,
        }
        let mut plain = true;
        if self.bytes.get(self.index) == Some(&b'.') {
            plain = false;
            self.index += 1;
            if !self.bytes.get(self.index)?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        if let Some(b'e' | b'E') = self.bytes.get(self.index) {
            plain = false;
            self.index += 1;
            if let Some(b'+' | b'-') = self.bytes.get(self.index) {
                self.index += 1;
            }
            if !self.bytes.get(self.index)?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        let lexeme = &self.source[start..self.index];
        // Up to 18 digits always fit an `int64`.
        if plain && lexeme.len() <= 18 {
            if let Ok(value) = lexeme.parse::<i64>() {
                return Some(T::int(value));
            }
        }
        classify_number::<T>(lexeme)
    }

    fn digits(&mut self) {
        while self.bytes.get(self.index).is_some_and(u8::is_ascii_digit) {
            self.index += 1;
        }
    }
}

pub fn dumps(value: &JsonValue, indent: Option<i64>) -> Result<String, JsonCodecError> {
    if let Some(indent) = indent {
        if !(0..=MAX_JSON_INDENT).contains(&indent) {
            return Err(JsonCodecError::InvalidIndent {
                indent,
                maximum: MAX_JSON_INDENT,
            });
        }
    }

    let mut output = BoundedOutput::with_room();
    write_value(&mut output, value, indent.map(|value| value as usize), 0)?;
    Ok(output.text)
}

#[cfg(test)]
impl JsonValue {
    pub fn object(entries: Vec<(String, JsonValue)>) -> Self {
        let mut unique = ObjectBuilder::try_with_capacity(entries.len())
            .expect("test JSON object allocation should succeed");
        for (key, value) in entries {
            unique
                .insert(key, value)
                .expect("test JSON object allocation should succeed");
        }
        Self::Object(unique.finish())
    }
}

fn validate_source_depth(source: &str) -> Result<(), JsonCodecError> {
    match first_offset_deeper_than(source, MAX_JSON_DEPTH) {
        Some(offset) => {
            let (line, column) = line_column_for_offset(source, offset);
            Err(JsonCodecError::NestingTooDeep {
                limit: MAX_JSON_DEPTH,
                line,
                column,
                offset,
            })
        }
        None => Ok(()),
    }
}

/// Whether no array or object in `source` opens deeper than `limit`. Text
/// inside strings does not count.
pub fn nesting_at_most(source: &str, limit: usize) -> bool {
    first_offset_deeper_than(source, limit).is_none()
}

/// The offset of the first `[` or `{` that opens past `limit` levels.
fn first_offset_deeper_than(source: &str, limit: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        match byte {
            b'"' => {
                in_string = true;
                index += 1;
            }
            b'[' | b'{' => {
                depth += 1;
                if depth > limit {
                    return Some(index);
                }
                index += 1;
            }
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                index += 1;
            }
        }
    }
    None
}

fn validate_syntax(source: &str) -> Result<(), JsonCodecError> {
    let mut deserializer = serde_json::Deserializer::from_str(source);
    deserializer.disable_recursion_limit();
    IgnoredAny::deserialize(&mut deserializer)
        .and_then(|_| deserializer.end())
        .map_err(|error| syntax_error(source, error))
}

fn validate_number_ranges(source: &str) -> Result<(), JsonCodecError> {
    let bytes = source.as_bytes();
    let mut index = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        match byte {
            b'"' => {
                in_string = true;
                index += 1;
            }
            b'-' | b'0'..=b'9' => {
                let start = index;
                while index < bytes.len()
                    && matches!(bytes[index], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    index += 1;
                }
                let lexeme = &source[start..index];
                if classify_number::<JsonValue>(lexeme).is_none() {
                    let (line, column) = line_column_for_offset(source, start);
                    return Err(JsonCodecError::NumberOutOfRange {
                        line,
                        column,
                        offset: start,
                    });
                }
            }
            _ => index += 1,
        }
    }
    Ok(())
}

fn advance_byte_position(byte: u8, line: &mut usize, column: &mut usize) {
    if byte == b'\n' {
        *line += 1;
        *column = 1;
    } else {
        *column += 1;
    }
}

/// A number a parse read, in the class [`classify_number`] gives it.
pub(crate) enum JsonNumber {
    Int(i64),
    Float(f64),
}

/// The number `lexeme` spells, as the fast parser classifies it: `plain`
/// when it has no fraction or exponent.
pub(crate) fn json_number(lexeme: &str, plain: bool) -> Option<JsonNumber> {
    // Up to 18 digits always fit an `int64`.
    if plain && lexeme.len() <= 18 {
        if let Ok(value) = lexeme.parse::<i64>() {
            return Some(JsonNumber::Int(value));
        }
    }
    if let Some(value) = exact_integral_i64(lexeme) {
        return Some(JsonNumber::Int(value));
    }
    lexeme
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map(JsonNumber::Float)
}

fn classify_number<T: JsonTree>(lexeme: &str) -> Option<T> {
    if let Some(value) = exact_integral_i64(lexeme) {
        return Some(T::int(value));
    }
    lexeme
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map(T::float)
}

fn exact_integral_i64(lexeme: &str) -> Option<i64> {
    let (negative, unsigned) = match lexeme.strip_prefix('-') {
        Some(unsigned) => (true, unsigned),
        None => (false, lexeme),
    };
    let (mantissa, exponent_text) = unsigned
        .split_once(['e', 'E'])
        .map_or((unsigned, None), |(mantissa, exponent)| {
            (mantissa, Some(exponent))
        });
    let (integer, fraction) = mantissa
        .split_once('.')
        .map_or((mantissa, ""), |(integer, fraction)| (integer, fraction));

    // The usual decimal ends in a digit that is not zero.
    if exponent_text.is_none() && fraction.bytes().last().is_some_and(|digit| digit != b'0') {
        return None;
    }

    let digits = || integer.bytes().chain(fraction.bytes());
    if digits().all(|digit| digit == b'0') {
        return Some(0);
    }

    let exponent = exponent_text.map_or(0, |text| {
        text.parse::<i128>().unwrap_or_else(|_| {
            if text.starts_with('-') {
                i128::MIN / 2
            } else {
                i128::MAX / 2
            }
        })
    });
    let scale = exponent.saturating_sub(fraction.len() as i128);
    let total_digits = integer.len().checked_add(fraction.len())?;

    let mut magnitude = 0i128;
    if scale < 0 {
        let removed = usize::try_from(scale.saturating_neg()).ok()?;
        if removed > total_digits {
            return None;
        }
        let kept = total_digits - removed;
        if digits().skip(kept).any(|digit| digit != b'0') {
            return None;
        }
        for digit in digits().take(kept) {
            magnitude = magnitude
                .checked_mul(10)?
                .checked_add(i128::from(digit - b'0'))?;
        }
    } else {
        for digit in digits() {
            magnitude = magnitude
                .checked_mul(10)?
                .checked_add(i128::from(digit - b'0'))?;
        }
        let appended_zeroes = u32::try_from(scale).ok()?;
        magnitude = magnitude.checked_mul(10i128.checked_pow(appended_zeroes)?)?;
    }

    let signed = if negative {
        magnitude.checked_neg()?
    } else {
        magnitude
    };
    i64::try_from(signed).ok()
}

const JSON_ALLOCATION_FAILED_SENTINEL: &str = "__aura_json_allocation_failed__";
const JSON_MATERIALIZATION_TOO_LARGE_SENTINEL: &str = "__aura_json_materialization_too_large__";

fn deserialize_error(source: &str, error: serde_json::Error) -> JsonCodecError {
    let rendered = error.to_string();
    if rendered.starts_with(JSON_ALLOCATION_FAILED_SENTINEL) {
        JsonCodecError::AllocationFailed
    } else if rendered.starts_with(JSON_MATERIALIZATION_TOO_LARGE_SENTINEL) {
        JsonCodecError::MaterializationTooLarge {
            limit: MAX_JSON_VALUE_NODES,
        }
    } else {
        syntax_error(source, error)
    }
}

fn syntax_error(source: &str, error: serde_json::Error) -> JsonCodecError {
    let serde_line = error.line();
    let serde_column = error.column();
    let offset = if error.is_eof() {
        source.len()
    } else {
        byte_offset_for_line_column(source, serde_line, serde_column)
    };
    let (line, column) = line_column_for_offset(source, offset);
    let rendered = error.to_string();
    let location_suffix = format!(" at line {serde_line} column {serde_column}");
    let message = rendered
        .strip_suffix(&location_suffix)
        .unwrap_or(&rendered)
        .to_owned();
    JsonCodecError::Syntax {
        message,
        line,
        column,
        offset,
    }
}

fn byte_offset_for_line_column(source: &str, target_line: usize, target_column: usize) -> usize {
    let mut line = 1usize;
    let mut column = 1usize;
    for (offset, byte) in source.bytes().enumerate() {
        if line == target_line && column == target_column {
            return offset;
        }
        advance_byte_position(byte, &mut line, &mut column);
    }
    source.len()
}

fn line_column_for_offset(source: &str, target_offset: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut column = 1usize;
    for (offset, character) in source.char_indices() {
        if offset >= target_offset {
            break;
        }
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

fn try_vec_with_capacity<T>(capacity: usize) -> Result<Vec<T>, TryReserveError> {
    let mut values = Vec::new();
    values.try_reserve(capacity)?;
    Ok(values)
}

fn try_push<T>(values: &mut Vec<T>, value: T) -> Result<(), TryReserveError> {
    values.try_reserve(1)?;
    values.push(value);
    Ok(())
}

fn try_owned_string(value: &str) -> Result<String, TryReserveError> {
    try_owned_string_with_capacity(value, value.len())
}

fn try_owned_string_with_capacity(value: &str, capacity: usize) -> Result<String, TryReserveError> {
    let mut owned = String::new();
    owned.try_reserve(capacity.max(value.len()))?;
    owned.push_str(value);
    Ok(owned)
}

macro_rules! try_serde_allocation {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(_) => return Err(de::Error::custom(JSON_ALLOCATION_FAILED_SENTINEL)),
        }
    };
}

struct JsonMaterializationBudget {
    remaining: usize,
}

impl JsonMaterializationBudget {
    fn new() -> Self {
        Self {
            remaining: MAX_JSON_VALUE_NODES,
        }
    }

    fn claim<E: de::Error>(&mut self) -> Result<(), E> {
        if self.remaining == 0
            || !crate::builtin_limit::fits((MAX_JSON_VALUE_NODES - self.remaining + 1) as u64 * 16)
        {
            Err(E::custom(JSON_MATERIALIZATION_TOO_LARGE_SENTINEL))
        } else {
            self.remaining -= 1;
            Ok(())
        }
    }
}

struct JsonValueSeed<'a, T> {
    budget: &'a mut JsonMaterializationBudget,
    tree: std::marker::PhantomData<T>,
}

impl<'de, T: JsonTree> DeserializeSeed<'de> for JsonValueSeed<'_, T> {
    type Value = T;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        self.budget.claim::<D::Error>()?;
        deserializer.deserialize_any(JsonValueVisitor {
            budget: self.budget,
            tree: self.tree,
        })
    }
}

impl<'de> Deserialize<'de> for JsonValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut budget = JsonMaterializationBudget::new();
        JsonValueSeed {
            budget: &mut budget,
            tree: std::marker::PhantomData,
        }
        .deserialize(deserializer)
    }
}

struct JsonValueVisitor<'a, T> {
    budget: &'a mut JsonMaterializationBudget,
    tree: std::marker::PhantomData<T>,
}

impl<'de, T: JsonTree> Visitor<'de> for JsonValueVisitor<'_, T> {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    // This codec only deserializes from serde_json's StrRead pipeline:
    // arbitrary-precision decimal/float lexemes arrive through `visit_map`,
    // strings through `visit_str`, and JSON null through `visit_unit`.
    // The optional `visit_f64`, `visit_string`, and `visit_none` callbacks
    // therefore are intentionally not part of this visitor's surface.

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(T::boolean(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(T::int(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(i64::try_from(value).map_or_else(|_| T::float(value as f64), T::int))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(try_serde_allocation!(T::string(value)))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(T::null())
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let initial_capacity = sequence.size_hint().unwrap_or(0).min(self.budget.remaining);
        let mut values = try_serde_allocation!(try_vec_with_capacity(initial_capacity));
        while let Some(value) = sequence.next_element_seed(JsonValueSeed {
            budget: &mut *self.budget,
            tree: self.tree,
        })? {
            try_serde_allocation!(try_push(&mut values, value));
        }
        Ok(T::array(values))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let Some(first_key) = map.next_key::<JsonMapKey>()? else {
            return Ok(T::object(try_serde_allocation!(T::object_with_capacity(0))));
        };

        match first_key {
            JsonMapKey::ArbitraryPrecisionNumber => {
                let lexeme = map.next_value::<FallibleString>()?;
                match classify_number::<T>(&lexeme.0) {
                    Some(value) => Ok(value),
                    None => Err(de::Error::custom("JSON number is outside float64 range")),
                }
            }
            JsonMapKey::Object(first_key) => {
                let capacity = map
                    .size_hint()
                    .unwrap_or(0)
                    .saturating_add(1)
                    .min(self.budget.remaining);
                let mut entries = try_serde_allocation!(T::object_with_capacity(capacity));
                let value = map.next_value_seed(JsonValueSeed {
                    budget: &mut *self.budget,
                    tree: self.tree,
                })?;
                try_serde_allocation!(T::object_insert(&mut entries, first_key, value));
                while let Some(key) = map.next_key::<FallibleString>()? {
                    let value = map.next_value_seed(JsonValueSeed {
                        budget: &mut *self.budget,
                        tree: self.tree,
                    })?;
                    try_serde_allocation!(T::object_insert(&mut entries, key.0, value));
                }
                Ok(T::object(entries))
            }
        }
    }
}

const ARBITRARY_PRECISION_NUMBER_KEY: &str = "$serde_json::private::Number";

struct FallibleString(String);

impl<'de> Deserialize<'de> for FallibleString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_string(FallibleStringVisitor)
    }
}

struct FallibleStringVisitor;

impl<'de> Visitor<'de> for FallibleStringVisitor {
    type Value = FallibleString;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON string")
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        self.visit_str(value)
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(FallibleString(try_serde_allocation!(try_owned_string(
            value
        ))))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(FallibleString(value))
    }
}

enum JsonMapKey {
    ArbitraryPrecisionNumber,
    Object(String),
}

impl<'de> Deserialize<'de> for JsonMapKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // serde_json presents an arbitrary-precision number as a synthetic
        // one-entry map. Its synthetic key forwards `deserialize_option`
        // directly to a string visitor, while a real JSON object key enters
        // through `visit_some`. Probe that distinction before looking at the
        // key text so a user key equal to serde_json's marker stays ordinary
        // object data.
        deserializer.deserialize_option(JsonMapKeyVisitor)
    }
}

struct JsonMapKeyVisitor;

impl<'de> Visitor<'de> for JsonMapKeyVisitor {
    type Value = JsonMapKey;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object key or arbitrary-precision number marker")
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        FallibleString::deserialize(deserializer).map(|key| JsonMapKey::Object(key.0))
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        self.visit_str(value)
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if value == ARBITRARY_PRECISION_NUMBER_KEY {
            Ok(JsonMapKey::ArbitraryPrecisionNumber)
        } else {
            Err(E::custom(
                "invalid serde_json arbitrary-precision number marker",
            ))
        }
    }
}

pub struct ObjectBuilder {
    entries: Vec<(String, JsonValue)>,
    entry_indexes: HashMap<String, usize>,
}

impl ObjectBuilder {
    fn try_with_capacity(capacity: usize) -> Result<Self, TryReserveError> {
        let entries = try_vec_with_capacity(capacity)?;
        let mut entry_indexes = HashMap::new();
        entry_indexes.try_reserve(capacity)?;
        Ok(Self {
            entries,
            entry_indexes,
        })
    }

    fn insert(&mut self, key: String, value: JsonValue) -> Result<(), TryReserveError> {
        record_object_key_probe();
        if let Some(index) = self.entry_indexes.get(key.as_str()).copied() {
            self.entries[index].1 = value;
            return Ok(());
        }

        self.entries.try_reserve(1)?;
        self.entry_indexes.try_reserve(1)?;
        let index_key = try_owned_string(&key)?;

        let entry_index = self.entries.len();
        self.entries.push((key, value));
        self.entry_indexes.insert(index_key, entry_index);
        Ok(())
    }

    fn finish(self) -> Vec<(String, JsonValue)> {
        self.entries
    }
}

#[cfg(test)]
thread_local! {
    static OBJECT_KEY_PROBE_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
fn record_object_key_probe() {
    OBJECT_KEY_PROBE_COUNT.with(|count| count.set(count.get() + 1));
}

#[cfg(not(test))]
fn record_object_key_probe() {}

#[cfg(test)]
fn reset_object_key_probe_count() {
    OBJECT_KEY_PROBE_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
fn object_key_probe_count() -> usize {
    OBJECT_KEY_PROBE_COUNT.with(Cell::get)
}

#[derive(Default)]
pub(crate) struct BoundedOutput {
    pub(crate) text: String,
}

/// The bytes a JSON dump's output starts with room for, as serde_json's
/// `to_string` starts: a small document is written with no growth, and a
/// larger one skips the first few doublings.
pub(crate) const INITIAL_OUTPUT_ROOM: usize = 128;

impl BoundedOutput {
    /// An empty output with room for [`INITIAL_OUTPUT_ROOM`] bytes.
    pub(crate) fn with_room() -> Self {
        Self {
            text: String::with_capacity(INITIAL_OUTPUT_ROOM),
        }
    }

    pub(crate) fn push_str(&mut self, text: &str) -> Result<(), JsonCodecError> {
        check_output_len(self.text.len(), text.len())?;
        reserve_text(&mut self.text, text.len()).map_err(allocation_error)?;
        self.text.push_str(text);
        Ok(())
    }

    /// `text` between double quotes, as three `push_str` calls would write
    /// it.
    pub(crate) fn push_quoted(&mut self, text: &str) -> Result<(), JsonCodecError> {
        let added = text
            .len()
            .checked_add(2)
            .ok_or(JsonCodecError::OutputTooLarge {
                limit_bytes: MAX_JSON_OUTPUT_BYTES as u64,
            })?;
        check_output_len(self.text.len(), added)?;
        reserve_text(&mut self.text, added).map_err(allocation_error)?;
        self.text.push('"');
        self.text.push_str(text);
        self.text.push('"');
        Ok(())
    }
}

fn allocation_error(_: std::collections::TryReserveError) -> JsonCodecError {
    JsonCodecError::AllocationFailed
}

struct BoundedIoWriter<'a> {
    output: &'a mut BoundedOutput,
    failure: Option<JsonCodecError>,
}

impl io::Write for BoundedIoWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // CompactFormatter's numeric methods only emit ASCII.
        let text = std::str::from_utf8(bytes).expect("JSON numeric formatter emits valid UTF-8");
        match self.output.push_str(text) {
            Ok(()) => Ok(bytes.len()),
            Err(error) => {
                self.failure = Some(error);
                Err(io::ErrorKind::Other.into())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn write_int(output: &mut BoundedOutput, value: i64) -> Result<(), JsonCodecError> {
    let mut writer = BoundedIoWriter {
        output,
        failure: None,
    };
    let result = CompactFormatter.write_i64(&mut writer, value);
    finish_number_write(writer, result)
}

/// Compare one parsed number with the spelling used by the compact
/// writer. A shorter spelling must end at the same token boundary.
pub(crate) fn compact_float_matches(source: &str, value: f64) -> bool {
    let mut buffer = [0u8; 32];
    let mut writer = buffer.as_mut_slice();
    if !value.is_finite() || CompactFormatter.write_f64(&mut writer, value).is_err() {
        return false;
    }
    let written = 32 - writer.len();
    let Some(rest) = source.as_bytes().strip_prefix(&buffer[..written]) else {
        return false;
    };
    matches!(rest.first(), None | Some(b',' | b']' | b'}'))
}

pub(crate) fn write_float(output: &mut BoundedOutput, value: f64) -> Result<(), JsonCodecError> {
    let mut writer = BoundedIoWriter {
        output,
        failure: None,
    };
    let result = CompactFormatter.write_f64(&mut writer, value);
    finish_number_write(writer, result)
}

fn finish_number_write(
    writer: BoundedIoWriter<'_>,
    result: io::Result<()>,
) -> Result<(), JsonCodecError> {
    match result {
        Ok(()) => Ok(()),
        Err(_) => Err(writer
            .failure
            .expect("bounded numeric writer records every I/O failure")),
    }
}

fn write_value(
    output: &mut BoundedOutput,
    value: &JsonValue,
    indent: Option<usize>,
    root_depth: usize,
) -> Result<(), JsonCodecError> {
    enum WriteFrame<'a> {
        Array {
            values: &'a [JsonValue],
            next_index: usize,
            depth: usize,
            child_depth: usize,
        },
        Object {
            sorted: Vec<SortedObjectEntry<'a>>,
            next_sorted_index: usize,
            depth: usize,
            child_depth: usize,
        },
    }

    let mut frames = Vec::new();
    let mut next = Some((value, root_depth));

    loop {
        if let Some((value, depth)) = next.take() {
            match value {
                JsonValue::Null => output.push_str("null")?,
                JsonValue::Bool(value) => output.push_str(if *value { "true" } else { "false" })?,
                JsonValue::Int(value) => write_int(output, *value)?,
                JsonValue::Float(value) if value.is_finite() => write_float(output, *value)?,
                JsonValue::Float(_) => return Err(JsonCodecError::NonFiniteNumber),
                JsonValue::String(value) => write_string(output, value)?,
                JsonValue::Array(values) => {
                    let child_depth = checked_dump_depth(depth)?;
                    output.push_str("[")?;
                    if let Some(value) = values.first() {
                        write_item_prefix(output, indent, child_depth)?;
                        frames.try_reserve(1).map_err(allocation_error)?;
                        frames.push(WriteFrame::Array {
                            values,
                            next_index: 1,
                            depth,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    } else {
                        write_container_suffix(output, indent, depth, false)?;
                        output.push_str("]")?;
                    }
                }
                JsonValue::Object(entries) => {
                    let child_depth = checked_dump_depth(depth)?;
                    let sorted = sorted_object_entries_with_capacity(entries, entries.len())?;
                    output.push_str("{")?;
                    if sorted.is_empty() {
                        write_container_suffix(output, indent, depth, false)?;
                        output.push_str("}")?;
                    } else {
                        let mut last_duplicate = 0;
                        let key = sorted[last_duplicate].1;
                        while last_duplicate + 1 < sorted.len()
                            && sorted[last_duplicate + 1].1 == key
                        {
                            last_duplicate += 1;
                        }
                        let value = sorted[last_duplicate].2;
                        write_item_prefix(output, indent, child_depth)?;
                        write_string(output, key)?;
                        output.push_str(if indent.is_some() { ": " } else { ":" })?;
                        frames.try_reserve(1).map_err(allocation_error)?;
                        frames.push(WriteFrame::Object {
                            sorted,
                            next_sorted_index: last_duplicate + 1,
                            depth,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    }
                }
            }
        } else {
            let frame = frames
                .pop()
                .expect("iterative JSON writer always has a pending frame");
            match frame {
                WriteFrame::Array {
                    values,
                    next_index,
                    depth,
                    child_depth,
                } => {
                    if let Some(value) = values.get(next_index) {
                        output.push_str(",")?;
                        write_item_prefix(output, indent, child_depth)?;
                        frames.try_reserve(1).map_err(allocation_error)?;
                        frames.push(WriteFrame::Array {
                            values,
                            next_index: next_index + 1,
                            depth,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    } else {
                        write_container_suffix(output, indent, depth, !values.is_empty())?;
                        output.push_str("]")?;
                    }
                }
                WriteFrame::Object {
                    sorted,
                    next_sorted_index,
                    depth,
                    child_depth,
                } => {
                    if next_sorted_index < sorted.len() {
                        let mut last_duplicate = next_sorted_index;
                        let key = sorted[last_duplicate].1;
                        while last_duplicate + 1 < sorted.len()
                            && sorted[last_duplicate + 1].1 == key
                        {
                            last_duplicate += 1;
                        }
                        let value = sorted[last_duplicate].2;
                        output.push_str(",")?;
                        write_item_prefix(output, indent, child_depth)?;
                        write_string(output, key)?;
                        output.push_str(if indent.is_some() { ": " } else { ":" })?;
                        frames.try_reserve(1).map_err(allocation_error)?;
                        frames.push(WriteFrame::Object {
                            sorted,
                            next_sorted_index: last_duplicate + 1,
                            depth,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    } else {
                        write_container_suffix(output, indent, depth, !sorted.is_empty())?;
                        output.push_str("}")?;
                    }
                }
            }
        }

        if next.is_none() && frames.is_empty() {
            return Ok(());
        }
    }
}

type SortedObjectEntry<'a> = (usize, &'a str, &'a JsonValue);

fn sorted_object_entries_with_capacity<'a>(
    entries: &'a [(String, JsonValue)],
    capacity: usize,
) -> Result<Vec<SortedObjectEntry<'a>>, JsonCodecError> {
    let mut sorted = Vec::new();
    sorted
        .try_reserve(capacity.max(entries.len()))
        .map_err(allocation_error)?;
    sorted.extend(
        entries
            .iter()
            .enumerate()
            .map(|(index, (key, value))| (index, key.as_str(), value)),
    );
    sorted.sort_unstable_by(|left, right| left.1.cmp(right.1).then_with(|| left.0.cmp(&right.0)));
    Ok(sorted)
}

fn checked_dump_depth(depth: usize) -> Result<usize, JsonCodecError> {
    let child_depth = depth + 1;
    if child_depth > MAX_JSON_DEPTH {
        Err(JsonCodecError::NestingTooDeep {
            limit: MAX_JSON_DEPTH,
            line: 0,
            column: 0,
            offset: 0,
        })
    } else {
        Ok(child_depth)
    }
}

pub(crate) fn write_item_prefix(
    output: &mut BoundedOutput,
    indent: Option<usize>,
    depth: usize,
) -> Result<(), JsonCodecError> {
    if let Some(indent) = indent {
        output.push_str("\n")?;
        write_spaces(output, indent.saturating_mul(depth))?;
    }
    Ok(())
}

pub(crate) fn write_container_suffix(
    output: &mut BoundedOutput,
    indent: Option<usize>,
    depth: usize,
    nonempty: bool,
) -> Result<(), JsonCodecError> {
    if nonempty {
        if let Some(indent) = indent {
            output.push_str("\n")?;
            write_spaces(output, indent.saturating_mul(depth))?;
        }
    }
    Ok(())
}

fn write_spaces(output: &mut BoundedOutput, count: usize) -> Result<(), JsonCodecError> {
    const SPACES: &str = "                ";
    let mut remaining = count;
    while remaining > 0 {
        let next = remaining.min(SPACES.len());
        output.push_str(&SPACES[..next])?;
        remaining -= next;
    }
    Ok(())
}

pub(crate) fn write_string(output: &mut BoundedOutput, value: &str) -> Result<(), JsonCodecError> {
    let bytes = value.as_bytes();
    // Only ASCII bytes are escaped, and no byte of a multi-byte UTF-8
    // sequence is ASCII, so the text splits at escapes on byte offsets.
    let first = plain_json_run(bytes);
    if first == bytes.len() {
        return output.push_quoted(value);
    }
    output.push_str("\"")?;
    let mut unescaped_start = 0usize;
    for (offset, &byte) in bytes.iter().enumerate().skip(first) {
        if !json_escape_needed(byte) {
            continue;
        }
        if unescaped_start < offset {
            output.push_str(&value[unescaped_start..offset])?;
        }
        let escaped = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x0c => "\\f",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let code = usize::from(byte);
                let escaped = [b'\\', b'u', b'0', b'0', HEX[code >> 4], HEX[code & 0x0f]];
                // Every byte in the escape is ASCII.
                output
                    .push_str(std::str::from_utf8(&escaped).expect("JSON escape is valid UTF-8"))?;
                unescaped_start = offset + 1;
                continue;
            }
        };
        output.push_str(escaped)?;
        unescaped_start = offset + 1;
    }
    if unescaped_start < value.len() {
        output.push_str(&value[unescaped_start..])?;
    }
    output.push_str("\"")
}

/// How many bytes at the start of `bytes` a JSON string holds as they
/// are: those before the first quote, backslash, or control character.
/// Eight bytes at a time are tested as one word. A byte of the word is
/// marked in its high bit when it is below 0x20, or equal to the quote or
/// the backslash; the subtraction that marks it can carry a mark only
/// upward from a marked byte, so the lowest mark is always a true one.
#[inline]
pub(crate) fn plain_json_run(bytes: &[u8]) -> usize {
    const ONES: u64 = u64::from_ne_bytes([1; 8]);
    const HIGH: u64 = ONES << 7;
    let mut offset = 0;
    while let Some(word) = bytes.get(offset..offset + 8) {
        let word = u64::from_le_bytes(word.try_into().expect("eight bytes"));
        let quote = word ^ (ONES * u64::from(b'"'));
        let backslash = word ^ (ONES * u64::from(b'\\'));
        let marks = ((word.wrapping_sub(ONES * 0x20) & !word)
            | (quote.wrapping_sub(ONES) & !quote)
            | (backslash.wrapping_sub(ONES) & !backslash))
            & HIGH;
        if marks != 0 {
            return offset + (marks.trailing_zeros() / 8) as usize;
        }
        offset += 8;
    }
    let rest = &bytes[offset..];
    offset
        + rest
            .iter()
            .position(|&byte| json_escape_needed(byte))
            .unwrap_or(rest.len())
}

/// Whether a JSON string escapes `byte`: a quote, a backslash, or a
/// control character.
#[inline(always)]
fn json_escape_needed(byte: u8) -> bool {
    byte < 0x20 || byte == b'"' || byte == b'\\'
}

#[cfg(test)]
#[path = "json_codec_tests.rs"]
mod tests;
