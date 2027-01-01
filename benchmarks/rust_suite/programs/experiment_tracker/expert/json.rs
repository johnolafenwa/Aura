//! Reads and writes JSON. What is read is a list of nodes, each value before those that it
//! holds, which needs no memory for each array or object of its own.

use crate::error::{Fault, Result};
use crate::number::UNIT;
use crate::points::{Points, NAN};
use std::collections::HashSet;
use std::fmt::Write;

const MAX_DEPTH: usize = 64;
/// Objects with more keys than this get a set to find keys that come twice.
const FEW_KEYS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Null,
    True,
    False,
    Number,
    Text,
    Array,
    /// An array that is the points of a metric in the form that `export` writes.
    Points,
    Object,
}

struct Node {
    kind: Kind,
    /// Whether the text had escapes, and is in the list of those.
    decoded: bool,
    /// Where a number or the inside of a text starts and ends, or the position of a text with
    /// escapes or of points in their lists.
    start: usize,
    end: usize,
    /// The position of the node after this value and all that it holds.
    next: usize,
}

pub struct Json<'a> {
    text: &'a str,
    nodes: Vec<Node>,
    decoded: Vec<String>,
    points: Vec<Points>,
}

/// A value in a file.
#[derive(Clone, Copy)]
pub struct Value<'a> {
    json: &'a Json<'a>,
    at: usize,
}

impl<'a> Json<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Json<'a>> {
        let text = std::str::from_utf8(data).map_err(|_| Fault::Syntax)?;
        let mut parser = Parser {
            json: Json {
                text,
                nodes: Vec::new(),
                decoded: Vec::new(),
                points: Vec::new(),
            },
            at: 0,
        };
        parser.skip_space();
        parser.value(0)?;
        if parser.at < text.len() {
            return Err(Fault::Syntax);
        }
        Ok(parser.json)
    }

    pub fn root(&self) -> Value<'_> {
        Value { json: self, at: 0 }
    }

    fn text_at(&self, at: usize) -> &str {
        let node = &self.nodes[at];
        if node.decoded {
            &self.decoded[node.start]
        } else {
            &self.text[node.start..node.end]
        }
    }
}

impl<'a> Value<'a> {
    pub fn kind(self) -> Kind {
        self.json.nodes[self.at].kind
    }

    /// The text of a number or a text.
    pub fn text(self) -> &'a str {
        self.json.text_at(self.at)
    }

    /// The points, if they were read as such.
    pub fn points(self) -> Option<&'a Points> {
        let node = &self.json.nodes[self.at];
        (node.kind == Kind::Points).then(|| &self.json.points[node.start])
    }

    /// The values that an array holds, or the keys and values of an object in turn.
    pub fn items(self) -> impl Iterator<Item = Value<'a>> {
        let nodes = &self.json.nodes;
        let end = nodes[self.at].next;
        let mut at = self.at + 1;
        std::iter::from_fn(move || {
            let item = (at < end).then_some(Value {
                json: self.json,
                at,
            })?;
            at = nodes[at].next;
            Some(item)
        })
    }

    /// The keys and values of an object.
    pub fn pairs(self) -> impl Iterator<Item = (&'a str, Value<'a>)> {
        let mut items = self.items();
        std::iter::from_fn(move || Some((items.next()?.text(), items.next()?)))
    }

    /// The value under a key of an object.
    pub fn get(self, key: &str) -> Option<Value<'a>> {
        if self.kind() != Kind::Object {
            return None;
        }
        self.pairs().find(|pair| pair.0 == key).map(|pair| pair.1)
    }
}

struct Parser<'a> {
    json: Json<'a>,
    at: usize,
}

impl Parser<'_> {
    #[inline]
    fn peek(&self) -> u8 {
        // A zero byte fits nowhere, so it can stand for the end too.
        self.json.text.as_bytes().get(self.at).copied().unwrap_or(0)
    }

    #[inline]
    fn skip_space(&mut self) {
        while let b' ' | b'\t' | b'\r' | b'\n' = self.peek() {
            self.at += 1;
        }
    }

    /// Takes a byte and the space after it, if it is there.
    #[inline]
    fn accept(&mut self, byte: u8) -> bool {
        let found = self.peek() == byte;
        if found {
            self.at += 1;
            self.skip_space();
        }
        found
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        self.accept(byte).then_some(()).ok_or(Fault::Syntax)
    }

    /// Adds a node without others in it.
    fn push(&mut self, kind: Kind, start: usize, end: usize) {
        let next = self.json.nodes.len() + 1;
        self.json.nodes.push(Node {
            kind,
            decoded: false,
            start,
            end,
            next,
        });
    }

    fn word(&mut self, word: &str, kind: Kind) -> Result<()> {
        if !self.json.text.as_bytes()[self.at..].starts_with(word.as_bytes()) {
            return Err(Fault::Syntax);
        }
        self.push(kind, self.at, self.at + word.len());
        self.at += word.len();
        self.skip_space();
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<()> {
        match self.peek() {
            b'-' | b'0'..=b'9' => self.number(),
            b'[' | b'{' if depth == MAX_DEPTH => Err(Fault::Syntax),
            b'[' => self.array(depth),
            b'{' => self.object(depth),
            b'"' => self.string(),
            b'n' => self.word("null", Kind::Null),
            b't' => self.word("true", Kind::True),
            b'f' => self.word("false", Kind::False),
            _ => Err(Fault::Syntax),
        }
    }

    fn object(&mut self, depth: usize) -> Result<()> {
        let object = self.json.nodes.len();
        self.push(Kind::Object, self.at, self.at);
        self.expect(b'{')?;
        let mut keys = Vec::new();
        if !self.accept(b'}') {
            loop {
                let key = self.json.nodes.len();
                self.string()?;
                let name = self.json.text_at(key);
                if keys.len() < FEW_KEYS && keys.iter().any(|key| self.json.text_at(*key) == name) {
                    return Err(Fault::Syntax);
                }
                keys.push(key);
                self.expect(b':')?;
                self.value(depth + 1)?;
                if !self.accept(b',') {
                    self.expect(b'}')?;
                    break;
                }
            }
        }
        if keys.len() > FEW_KEYS {
            let mut seen = HashSet::new();
            if !keys.iter().all(|key| seen.insert(self.json.text_at(*key))) {
                return Err(Fault::Syntax);
            }
        }
        self.json.nodes[object].next = self.json.nodes.len();
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<()> {
        if depth + 1 < MAX_DEPTH && self.json.text.as_bytes()[self.at..].starts_with(b"[[") {
            if let Some((points, length)) = usual_points(&self.json.text.as_bytes()[self.at..]) {
                self.push(Kind::Points, self.json.points.len(), 0);
                self.json.points.push(points);
                self.at += length;
                self.skip_space();
                return Ok(());
            }
        }
        let array = self.json.nodes.len();
        self.push(Kind::Array, self.at, self.at);
        self.expect(b'[')?;
        if !self.accept(b']') {
            loop {
                self.value(depth + 1)?;
                if !self.accept(b',') {
                    self.expect(b']')?;
                    break;
                }
            }
        }
        self.json.nodes[array].next = self.json.nodes.len();
        Ok(())
    }

    #[inline]
    fn digits(&mut self) -> Result<()> {
        let start = self.at;
        while self.peek().is_ascii_digit() {
            self.at += 1;
        }
        (self.at > start).then_some(()).ok_or(Fault::Syntax)
    }

    fn number(&mut self) -> Result<()> {
        let start = self.at;
        if self.peek() == b'-' {
            self.at += 1;
        }
        if self.peek() == b'0' {
            self.at += 1;
        } else {
            self.digits()?;
        }
        if self.peek() == b'.' {
            self.at += 1;
            self.digits()?;
        }
        if let b'e' | b'E' = self.peek() {
            self.at += 1;
            if let b'+' | b'-' = self.peek() {
                self.at += 1;
            }
            self.digits()?;
        }
        self.push(Kind::Number, start, self.at);
        self.skip_space();
        Ok(())
    }

    /// Goes to the next quote, escape or byte that a text can't hold.
    fn skip_plain(&mut self) {
        while !matches!(self.peek(), b'"' | b'\\' | 0..=31) {
            self.at += 1;
        }
    }

    fn string(&mut self) -> Result<()> {
        if self.peek() != b'"' {
            return Err(Fault::Syntax);
        }
        self.at += 1;
        let start = self.at;
        self.skip_plain();
        if self.peek() == b'"' {
            self.push(Kind::Text, start, self.at);
        } else {
            let mut out = self.json.text[start..self.at].to_string();
            while self.peek() == b'\\' {
                out.push(self.escape()?);
                let start = self.at;
                self.skip_plain();
                out += &self.json.text[start..self.at];
            }
            if self.peek() != b'"' {
                return Err(Fault::Syntax);
            }
            self.push(Kind::Text, self.json.decoded.len(), 0);
            if let Some(node) = self.json.nodes.last_mut() {
                node.decoded = true;
            }
            self.json.decoded.push(out);
        }
        self.at += 1;
        self.skip_space();
        Ok(())
    }

    fn escape(&mut self) -> Result<char> {
        self.at += 1;
        let letter = self.peek();
        self.at += 1;
        Ok(match letter {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let mut units = vec![self.hex()?];
                if (0xd800..0xdc00).contains(&units[0]) {
                    if !self.json.text.as_bytes()[self.at..].starts_with(b"\\u") {
                        return Err(Fault::Syntax);
                    }
                    self.at += 2;
                    units.push(self.hex()?);
                }
                let character = char::decode_utf16(units).next();
                character
                    .and_then(|found| found.ok())
                    .ok_or(Fault::Syntax)?
            }
            _ => return Err(Fault::Syntax),
        })
    }

    fn hex(&mut self) -> Result<u16> {
        let digits = self
            .json
            .text
            .as_bytes()
            .get(self.at..self.at + 4)
            .ok_or(Fault::Syntax)?;
        self.at += 4;
        digits.iter().try_fold(0, |value, digit| {
            let digit = char::from(*digit).to_digit(16).ok_or(Fault::Syntax)?;
            Ok(value << 4 | digit as u16)
        })
    }
}

/// Reads digits from `at` on, and gives the value and where they end. None when there are none or
/// more than `most`, or a zero that JSON doesn't allow.
#[inline(always)]
fn usual_digits(data: &[u8], start: usize, most: usize) -> Option<(u64, usize)> {
    let (mut value, mut at) = (0u64, start);
    while let Some(digit) = data
        .get(at)
        .map(|byte| byte.wrapping_sub(b'0'))
        .filter(|digit| *digit < 10)
    {
        value = value.wrapping_mul(10).wrapping_add(u64::from(digit));
        at += 1;
    }
    let length = at - start;
    let fits = length > 0 && length <= most && (length == 1 || data[start] != b'0');
    fits.then_some((value, at))
}

/// Reads the points that `data` starts with and gives their length too. None when they are not
/// written in the usual way, without spaces and exponents, or not right.
fn usual_points(data: &[u8]) -> Option<(Points, usize)> {
    let mut points = Points::default();
    let mut at = 1;
    let mut next = 0;
    loop {
        if *data.get(at)? != b'[' {
            return None;
        }
        let (step, end) = usual_digits(data, at + 1, 15)?;
        if *data.get(end)? != b',' || step < next {
            return None;
        }
        next = step + 1;
        at = end + 1;
        let value = if *data.get(at)? == b'n' {
            if !data[at..].starts_with(b"null") {
                return None;
            }
            at += 4;
            NAN
        } else {
            let negative = data[at] == b'-';
            let (whole, end) = usual_digits(data, at + usize::from(negative), 9)?;
            at = end;
            let mut units = whole as i64 * UNIT;
            if *data.get(at)? == b'.' {
                let start = at + 1;
                let mut scale = UNIT;
                at = start;
                while let Some(digit) = data
                    .get(at)
                    .map(|b| b.wrapping_sub(b'0'))
                    .filter(|d| *d < 10)
                {
                    // After nine digits the scale is zero.
                    scale /= 10;
                    units += i64::from(digit) * scale;
                    at += 1;
                }
                if at == start || scale == 0 {
                    return None;
                }
            }
            if negative {
                -units
            } else {
                units
            }
        };
        if *data.get(at)? != b']' {
            return None;
        }
        points.push(step, value);
        match *data.get(at + 1)? {
            b',' => at += 2,
            b']' => return Some((points, at + 2)),
            _ => return None,
        }
    }
}

/// Adds a text as JSON.
pub fn push_quoted(out: &mut String, text: &str) {
    out.push('"');
    if text
        .bytes()
        .all(|byte| byte >= b' ' && byte != b'"' && byte != b'\\')
    {
        out.push_str(text);
        out.push('"');
        return;
    }
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}
