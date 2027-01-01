//! Strict JSON input with exact whole numbers, and compact output with sorted keys.
//! Shards are read with `strings_of`, which keeps nothing but the fields it is asked for.

use std::collections::BTreeMap;
use std::io::Write;

const MOST_SEPARATORS: usize = 200_000;
/// Deeper texts are refused, so that none can use up the stack.
const MOST_DEPTH: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// A number whose exact value fits in 64 bits.
    Whole(i64),
    /// Any other number. Nothing here needs its value.
    Real,
    Text(String),
    List(Vec<Value>),
    Object(Object),
}

pub type Object = BTreeMap<String, Value>;

impl Value {
    pub fn whole(&self) -> Option<i64> {
        match self {
            Value::Whole(number) => Some(*number),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn flag(&self) -> Option<bool> {
        match self {
            Value::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Value]> {
        match self {
            Value::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn object(&self) -> Option<&Object> {
        match self {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Value::Null | Value::Real => out.extend_from_slice(b"null"),
            Value::Bool(flag) => out.extend_from_slice(if *flag { &b"true"[..] } else { b"false" }),
            Value::Whole(number) => write!(out, "{number}").unwrap(),
            Value::Text(text) => write_text(text, out),
            Value::List(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    item.write(out);
                }
                out.push(b']');
            }
            Value::Object(fields) => {
                out.push(b'{');
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write_text(key, out);
                    out.push(b':');
                    value.write(out);
                }
                out.push(b'}');
            }
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = Vec::new();
        self.write(&mut out);
        String::from_utf8(out).expect("JSON output is made of strings")
    }
}

impl From<bool> for Value {
    fn from(flag: bool) -> Self {
        Value::Bool(flag)
    }
}

impl From<i64> for Value {
    fn from(number: i64) -> Self {
        Value::Whole(number)
    }
}

impl From<u64> for Value {
    fn from(number: u64) -> Self {
        Value::Whole(number as i64)
    }
}

impl From<usize> for Value {
    fn from(number: usize) -> Self {
        Value::Whole(number as i64)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Value::Text(text.to_string())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Value::Text(text)
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Self {
        Value::List(items.into_iter().map(Into::into).collect())
    }
}

pub fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

/// Adds a string as JSON.
pub fn write_text(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    let mut rest = text.as_bytes();
    loop {
        let plain = plain_length(rest);
        out.extend_from_slice(&rest[..plain]);
        let Some(&byte) = rest.get(plain) else { break };
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x08 => out.extend_from_slice(b"\\b"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            0x0c => out.extend_from_slice(b"\\f"),
            b'\r' => out.extend_from_slice(b"\\r"),
            byte => out.extend_from_slice(format!("\\u{byte:04x}").as_bytes()),
        }
        rest = &rest[plain + 1..];
    }
    out.push(b'"');
}

/// The value of a JSON text, or nothing if it isn't one.
pub fn parse(bytes: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(bytes).ok()?;
    if bytes
        .iter()
        .filter(|byte| matches!(byte, b',' | b'[' | b'{'))
        .count()
        > MOST_SEPARATORS
    {
        return None;
    }
    let mut parser = Parser {
        text,
        bytes,
        at: 0,
        depth: 0,
    };
    parser.space();
    let value = parser.value()?;
    parser.space();
    (parser.at == bytes.len()).then_some(value)
}

/// The fields of a JSON text that is an object.
pub fn parse_object(bytes: &[u8]) -> Option<Object> {
    match parse(bytes)? {
        Value::Object(fields) => Some(fields),
        _ => None,
    }
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str, value: Value) -> Option<Value> {
        let found = self.bytes[self.at..].starts_with(word.as_bytes());
        self.at += word.len();
        found.then_some(value)
    }

    fn value(&mut self) -> Option<Value> {
        match self.peek()? {
            b'{' | b'[' if self.depth == MOST_DEPTH => None,
            open @ (b'{' | b'[') => {
                self.depth += 1;
                let value = if open == b'{' {
                    self.object()
                } else {
                    self.list()
                };
                self.depth -= 1;
                value
            }
            b'"' => self.string().map(Value::Text),
            b't' => self.word("true", Value::Bool(true)),
            b'f' => self.word("false", Value::Bool(false)),
            b'n' => self.word("null", Value::Null),
            _ => self.number(),
        }
    }

    fn list(&mut self) -> Option<Value> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.take(b']') {
            return Some(Value::List(items));
        }
        loop {
            self.space();
            items.push(self.value()?);
            self.space();
            if self.take(b']') {
                return Some(Value::List(items));
            }
            if !self.take(b',') {
                return None;
            }
        }
    }

    fn object(&mut self) -> Option<Value> {
        self.at += 1;
        let mut fields = Object::new();
        self.space();
        if self.take(b'}') {
            return Some(Value::Object(fields));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return None;
            }
            let key = self.string()?;
            self.space();
            if !self.take(b':') {
                return None;
            }
            self.space();
            let value = self.value()?;
            fields.insert(key, value);
            self.space();
            if self.take(b'}') {
                return Some(Value::Object(fields));
            }
            if !self.take(b',') {
                return None;
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        let mut out = String::new();
        self.string_into(&mut out)?;
        Some(out)
    }

    /// Takes a string if it has no escapes, and gives the place of its bytes.
    fn plain_string(&mut self) -> Option<(usize, usize)> {
        let start = self.at + 1;
        let end = start + plain_length(&self.bytes[start..]);
        (self.bytes.get(end) == Some(&b'"')).then(|| {
            self.at = end + 1;
            (start, end)
        })
    }

    fn string_into(&mut self, out: &mut String) -> Option<()> {
        self.at += 1;
        loop {
            let plain = plain_length(&self.bytes[self.at..]);
            out.push_str(&self.text[self.at..self.at + plain]);
            self.at += plain;
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    return Some(());
                }
                b'\\' => {
                    self.at += 1;
                    out.push(self.escape()?);
                }
                _ => return None,
            }
        }
    }

    fn escape(&mut self) -> Option<char> {
        let kind = self.peek()?;
        self.at += 1;
        Some(match kind {
            b'"' | b'\\' | b'/' => kind as char,
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.unit()?;
                if (0xd800..0xdc00).contains(&first) {
                    if !(self.take(b'\\') && self.take(b'u')) {
                        return None;
                    }
                    let second = self.unit()?;
                    if !(0xdc00..0xe000).contains(&second) {
                        return None;
                    }
                    char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00))?
                } else {
                    char::from_u32(first)?
                }
            }
            _ => return None,
        })
    }

    /// The four digits of a `\u` escape.
    fn unit(&mut self) -> Option<u32> {
        let digits = self.bytes.get(self.at..self.at + 4)?;
        self.at += 4;
        digits.iter().try_fold(0, |value, &digit| {
            Some(value * 16 + (digit as char).to_digit(16)?)
        })
    }

    fn digits(&mut self) -> &str {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    fn number(&mut self) -> Option<Value> {
        let negative = self.take(b'-');
        let mut digits = self.digits().to_string();
        if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
            return None;
        }
        let mut exponent = 0i64;
        if self.take(b'.') {
            let fraction = self.digits();
            if fraction.is_empty() {
                return None;
            }
            exponent = -(fraction.len() as i64);
            digits.push_str(fraction);
        }
        if self.take(b'e') || self.take(b'E') {
            let down = self.take(b'-') || {
                self.take(b'+');
                false
            };
            let power = self.digits();
            if power.is_empty() {
                return None;
            }
            // A power this large is far out of range whatever the digits are.
            let power = power
                .parse::<i64>()
                .unwrap_or(i64::MAX / 4)
                .min(i64::MAX / 4);
            exponent += if down { -power } else { power };
        }
        Some(whole_number(negative, &digits, exponent).map_or(Value::Real, Value::Whole))
    }
}

/// `digits * 10^exponent` if it is a whole number of 64 bits.
fn whole_number(negative: bool, digits: &str, mut exponent: i64) -> Option<i64> {
    let short = digits.trim_start_matches('0').trim_end_matches('0');
    if short.is_empty() {
        return Some(0);
    }
    exponent += (digits.len() - digits.trim_end_matches('0').len()) as i64;
    if exponent < 0 || exponent + short.len() as i64 > 19 {
        return None;
    }
    let size = short.parse::<i128>().ok()? * 10i128.pow(exponent as u32);
    i64::try_from(if negative { -size } else { size }).ok()
}

/// One field that `strings_of` looks for.
#[derive(Default)]
pub struct Found {
    /// The string without its escapes, if it had any.
    decoded: String,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Missing,
    /// Not a string.
    Wrong,
    /// A string without escapes, by its place in the text.
    Plain(usize, usize),
    Decoded,
}

impl Found {
    /// The string, nothing if the field is missing, or an outer `None` if it is something else.
    pub fn string<'a>(&'a self, text: &'a str) -> Option<Option<&'a str>> {
        match self.state {
            State::Missing => Some(None),
            State::Wrong => None,
            State::Plain(start, end) => Some(Some(&text[start..end])),
            State::Decoded => Some(Some(&self.decoded)),
        }
    }
}

/// Checks a JSON text that is an object and finds some of its fields.
pub fn strings_of<const N: usize>(
    text: &str,
    names: [&str; N],
    found: &mut [Found; N],
) -> Option<()> {
    let bytes = text.as_bytes();
    if bytes.len() > MOST_SEPARATORS
        && bytes
            .iter()
            .filter(|byte| matches!(byte, b',' | b'[' | b'{'))
            .count()
            > MOST_SEPARATORS
    {
        return None;
    }
    for found in found.iter_mut() {
        found.state = State::Missing;
    }
    let mut parser = Parser {
        text,
        bytes,
        at: 0,
        depth: 0,
    };
    parser.space();
    if !parser.take(b'{') {
        return None;
    }
    parser.space();
    if !parser.take(b'}') {
        loop {
            parser.space();
            if parser.peek() != Some(b'"') {
                return None;
            }
            let place = match parser.plain_string() {
                Some((start, end)) => names.iter().position(|name| *name == &text[start..end]),
                None => {
                    let key = parser.string()?;
                    names.iter().position(|name| *name == key)
                }
            };
            parser.space();
            if !parser.take(b':') {
                return None;
            }
            parser.space();
            if parser.peek() == Some(b'"') {
                let state = match parser.plain_string() {
                    Some((start, end)) => State::Plain(start, end),
                    None => {
                        let mut unwanted = String::new();
                        let out = place.map_or(&mut unwanted, |place| &mut found[place].decoded);
                        out.clear();
                        parser.string_into(out)?;
                        State::Decoded
                    }
                };
                if let Some(place) = place {
                    found[place].state = state;
                }
            } else {
                parser.value()?;
                if let Some(place) = place {
                    found[place].state = State::Wrong;
                }
            }
            parser.space();
            if parser.take(b'}') {
                break;
            }
            if !parser.take(b',') {
                return None;
            }
        }
    }
    parser.space();
    (parser.at == bytes.len()).then_some(())
}

/// How many bytes come before the next quote, backslash or control character.
fn plain_length(bytes: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const TOPS: u64 = 0x8080_8080_8080_8080;
    let zeros = |word: u64| word.wrapping_sub(ONES) & !word;
    let (words, rest) = bytes.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        let word = u64::from_le_bytes(*word);
        let below = word.wrapping_sub(ONES * 0x20) & !word;
        let hits = (zeros(word ^ (ONES * u64::from(b'"')))
            | zeros(word ^ (ONES * u64::from(b'\\')))
            | below)
            & TOPS;
        if hits != 0 {
            return i * 8 + hits.trailing_zeros() as usize / 8;
        }
    }
    let start = bytes.len() - rest.len();
    let special = |&byte: &u8| byte == b'"' || byte == b'\\' || byte < 0x20;
    start + rest.iter().position(special).unwrap_or(rest.len())
}
