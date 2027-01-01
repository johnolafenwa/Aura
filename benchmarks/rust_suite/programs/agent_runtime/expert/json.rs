//! Reading JSON. A failure is the offset of the first byte that can't continue a valid text.

use crate::bytes::find_special;
use crate::value::{number, Key, Object, Value};
use std::rc::Rc;

const DEEPEST: usize = 32;

pub fn parse(text: &str) -> Result<Value, usize> {
    let mut reader = Reader {
        text,
        bytes: text.as_bytes(),
        at: 0,
        depth: 0,
    };
    let value = reader.value()?;
    reader.space();
    if reader.at < text.len() {
        return Err(reader.at);
    }
    Ok(value)
}

struct Reader<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl Reader<'_> {
    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    #[inline]
    fn space(&mut self) {
        while self.peek().is_some_and(crate::text::is_space) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), usize> {
        if self.peek() != Some(byte) {
            return Err(self.at);
        }
        self.at += 1;
        Ok(())
    }

    fn value(&mut self) -> Result<Value, usize> {
        self.space();
        match self.peek() {
            Some(b'{') => self.nested(Reader::object),
            Some(b'[') => self.nested(Reader::list),
            Some(b'"') => Ok(Value::Text(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b't') => self.word("true", Value::Bool(true)),
            Some(b'f') => self.word("false", Value::Bool(false)),
            Some(b'n') => self.word("null", Value::Null),
            _ => Err(self.at),
        }
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, usize> {
        if !self.bytes[self.at..].starts_with(word.as_bytes()) {
            return Err(self.at);
        }
        self.at += word.len();
        Ok(value)
    }

    fn nested(&mut self, read: fn(&mut Self) -> Result<Value, usize>) -> Result<Value, usize> {
        if self.depth == DEEPEST {
            return Err(self.at);
        }
        self.at += 1;
        self.depth += 1;
        let value = read(self)?;
        self.depth -= 1;
        Ok(value)
    }

    fn list(&mut self) -> Result<Value, usize> {
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::list(items));
        }
        loop {
            items.push(self.value()?);
            self.space();
            if self.peek() == Some(b',') {
                self.at += 1;
            } else {
                self.expect(b']')?;
                return Ok(Value::list(items));
            }
        }
    }

    fn object(&mut self) -> Result<Value, usize> {
        let mut object = Object::default();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Object(Rc::new(object)));
        }
        loop {
            self.space();
            let start = self.at;
            if self.peek() != Some(b'"') {
                return Err(start);
            }
            let key = self.string()?;
            // Keys mostly come in order.
            let place = match object.entries.last() {
                Some((last, _)) if **last >= *key => object.find(&key).err().ok_or(start)?,
                _ => object.entries.len(),
            };
            self.space();
            self.expect(b':')?;
            let value = self.value()?;
            object.entries.insert(place, (Key::Shared(key), value));
            self.space();
            if self.peek() == Some(b',') {
                self.at += 1;
            } else {
                self.expect(b'}')?;
                return Ok(Value::Object(Rc::new(object)));
            }
        }
    }

    fn string(&mut self) -> Result<Rc<str>, usize> {
        self.at += 1;
        let start = self.at;
        self.at += find_special(&self.bytes[start..]);
        if self.peek() == Some(b'"') {
            self.at += 1;
            return Ok(Rc::from(&self.text[start..self.at - 1]));
        }
        let mut out = String::from(&self.text[start..self.at]);
        loop {
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(Rc::from(out));
                }
                Some(b'\\') => out.push(self.escape()?),
                _ => return Err(self.at),
            }
            let start = self.at;
            self.at += find_special(&self.bytes[start..]);
            out.push_str(&self.text[start..self.at]);
        }
    }

    fn escape(&mut self) -> Result<char, usize> {
        let start = self.at;
        self.at += 1;
        let Some(byte) = self.peek() else {
            return Err(self.at);
        };
        self.at += 1;
        Ok(match byte {
            b'"' | b'\\' | b'/' => char::from(byte),
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.unit(start)?;
                if !(0xd800..0xe000).contains(&first) {
                    return char::from_u32(first).ok_or(start);
                }
                if first >= 0xdc00 {
                    return Err(start);
                }
                for expected in *b"\\u" {
                    match self.peek() {
                        None => return Err(self.at),
                        Some(byte) if byte == expected => self.at += 1,
                        Some(_) => return Err(start),
                    }
                }
                let second = self.unit(start)?;
                if !(0xdc00..0xe000).contains(&second) {
                    return Err(start);
                }
                let code = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
                return char::from_u32(code).ok_or(start);
            }
            _ => return Err(start),
        })
    }

    /// The four hex digits of an escape that starts at `start`.
    fn unit(&mut self, start: usize) -> Result<u32, usize> {
        let mut code = 0;
        for _ in 0..4 {
            let byte = self.peek().ok_or(self.at)?;
            let digit = char::from(byte).to_digit(16).ok_or(start)?;
            code = code * 16 + digit;
            self.at += 1;
        }
        Ok(code)
    }

    fn digits(&mut self) -> Result<(), usize> {
        if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
            return Err(self.at);
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Value, usize> {
        let start = self.at;
        let mut whole = true;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else {
            self.digits()?;
        }
        if self.peek() == Some(b'.') {
            whole = false;
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            whole = false;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        let text = &self.text[start..self.at];
        if whole {
            text.parse().map(Value::Int).map_err(|_| start)
        } else {
            let float: f64 = text.parse().map_err(|_| start)?;
            number(float).map(Value::Float).ok_or(start)
        }
    }
}

/// Goes over canonical text without making values. It knows no other text, so a failure only means
/// that `parse` has to look.
pub struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(text: &'a str) -> Scanner<'a> {
        Scanner {
            bytes: text.as_bytes(),
            at: 0,
            depth: 0,
        }
    }

    fn take(&mut self, byte: u8) -> Option<()> {
        (self.bytes.get(self.at) == Some(&byte)).then(|| self.at += 1)
    }

    /// Goes over an object that is the whole text. `entry` gets its keys and the places of the
    /// texts of their values.
    pub fn object(&mut self, mut entry: impl FnMut(&'a [u8], usize, usize)) -> Option<()> {
        self.depth += 1;
        self.entries(&mut entry)?;
        (self.at == self.bytes.len()).then_some(())
    }

    fn entries(&mut self, entry: &mut dyn FnMut(&'a [u8], usize, usize)) -> Option<()> {
        self.take(b'{')?;
        if self.take(b'}').is_some() {
            return Some(());
        }
        let mut last: Option<&[u8]> = None;
        loop {
            // The order of keys with escapes is not that of their texts.
            let start = self.at + 1;
            self.take(b'"')?;
            self.at += find_special(&self.bytes[self.at..]);
            let key = &self.bytes[start..self.at];
            self.take(b'"')?;
            if last.is_some_and(|last| last >= key) {
                return None;
            }
            last = Some(key);
            self.take(b':')?;
            let start = self.at;
            self.value()?;
            entry(key, start, self.at);
            if self.take(b',').is_none() {
                return self.take(b'}');
            }
        }
    }

    fn value(&mut self) -> Option<()> {
        match *self.bytes.get(self.at)? {
            b'"' => self.string(),
            b'{' | b'[' if self.depth == DEEPEST => None,
            b'{' => {
                self.depth += 1;
                self.entries(&mut |_, _, _| {})?;
                self.depth -= 1;
                Some(())
            }
            b'[' => {
                self.at += 1;
                self.depth += 1;
                if self.take(b']').is_none() {
                    self.value()?;
                    while self.take(b',').is_some() {
                        self.value()?;
                    }
                    self.take(b']')?;
                }
                self.depth -= 1;
                Some(())
            }
            b't' => self.word(b"true"),
            b'f' => self.word(b"false"),
            b'n' => self.word(b"null"),
            _ => self.number(),
        }
    }

    fn word(&mut self, word: &[u8]) -> Option<()> {
        let found = self.bytes[self.at..].starts_with(word);
        found.then(|| self.at += word.len())
    }

    fn string(&mut self) -> Option<()> {
        self.at += 1;
        loop {
            self.at += find_special(&self.bytes[self.at..]);
            match self.bytes.get(self.at..self.at + 2) {
                Some([b'\\', b'"' | b'\\' | b'n' | b'r' | b't']) => self.at += 2,
                Some([b'\\', _]) => {
                    let code = self.bytes.get(self.at + 2..self.at + 6)?;
                    let is_canonical = match code {
                        [b'0', b'0', b'0', digit] => {
                            matches!(digit, b'0'..=b'8' | b'b' | b'c' | b'e' | b'f')
                        }
                        [b'0', b'0', b'1', digit] => matches!(digit, b'0'..=b'9' | b'a'..=b'f'),
                        _ => false,
                    };
                    if self.bytes[self.at + 1] != b'u' || !is_canonical {
                        return None;
                    }
                    self.at += 6;
                }
                _ => return self.take(b'"'),
            }
        }
    }

    /// The count of digits.
    fn digits(&mut self) -> usize {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        self.at - start
    }

    /// Takes numbers with so few digits that they surely are the text of their value.
    fn number(&mut self) -> Option<()> {
        let is_negative = self.take(b'-').is_some();
        let start = self.at;
        let count = self.digits();
        let is_zero = count == 1 && self.bytes[start] == b'0';
        if count == 0 || count > 18 || (count > 1 && self.bytes[start] == b'0') {
            return None;
        }
        if self.take(b'.').is_none() {
            return (!is_negative || !is_zero).then_some(());
        }
        let after = self.at;
        let places = self.digits();
        if count > 8 || places == 0 || places > 6 {
            return None;
        }
        let ends_in_zero = self.bytes[self.at - 1] == b'0';
        let is_whole = places == 1 && self.bytes[after] == b'0';
        let is_canonical = (!ends_in_zero || is_whole) && !(is_negative && is_zero && is_whole);
        is_canonical.then_some(())
    }
}
