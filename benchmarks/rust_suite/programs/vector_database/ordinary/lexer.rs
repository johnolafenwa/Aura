//! Splits a script into statements and those into tokens.

use crate::error::{ensure, Fault, Result};

const LONGEST_NAME: usize = 100;
const LARGEST_INT: u64 = 1 << 63;

const RESERVED: [&str; 10] = [
    "and", "or", "not", "in", "between", "is", "has", "null", "true", "false",
];
const SYMBOLS: [&str; 18] = [
    "==", "!=", "<=", ">=", "(", ")", "[", "]", "{", "}", ",", ":", ";", "*", "=", "<", ">", "-",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Name(String),
    Reserved(&'static str),
    /// At most 2^63.
    Int(u64),
    /// A number with a point, in thousandths. Too large ones are `u64::MAX`.
    Decimal(u64),
    Text(String),
    Symbol(&'static str),
}

/// The statements of a script, each as its tokens or the first fault in them.
pub struct Statements<'a> {
    rest: &'a [u8],
}

impl<'a> Statements<'a> {
    pub fn new(script: &'a [u8]) -> Statements<'a> {
        Statements { rest: script }
    }

    fn advance(&mut self, size: usize) -> &'a [u8] {
        let (taken, rest) = self.rest.split_at(size);
        self.rest = rest;
        taken
    }

    fn advance_while(&mut self, accept: impl Fn(u8) -> bool) -> &'a [u8] {
        let size = self
            .rest
            .iter()
            .position(|b| !accept(*b))
            .unwrap_or(self.rest.len());
        self.advance(size)
    }

    fn skip_space(&mut self) {
        loop {
            self.advance_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
            if !self.rest.starts_with(b"#") {
                return;
            }
            self.advance_while(|b| b != b'\n');
        }
    }

    /// Reads one token. It takes at least one byte, also when it fails.
    fn token(&mut self) -> Result<Token> {
        match self.rest[0] {
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => self.name(),
            b'0'..=b'9' => self.number(),
            b'"' => self.text(),
            _ => {
                let symbol = SYMBOLS.iter().find(|s| self.rest.starts_with(s.as_bytes()));
                self.advance(symbol.map_or(1, |s| s.len()));
                symbol.map(|s| Token::Symbol(s)).ok_or(Fault::Syntax)
            }
        }
    }

    fn name(&mut self) -> Result<Token> {
        let name = self.advance_while(|b| b.is_ascii_alphanumeric() || b == b'_');
        let name = std::str::from_utf8(name).map_err(|_| Fault::Syntax)?;
        ensure(name.len() <= LONGEST_NAME, Fault::Range)?;
        Ok(match RESERVED.iter().find(|word| **word == name) {
            Some(word) => Token::Reserved(word),
            None => Token::Name(name.to_string()),
        })
    }

    fn number(&mut self) -> Result<Token> {
        let whole = digits(self.advance_while(|b| b.is_ascii_digit()));
        if !self.rest.starts_with(b".") {
            ensure(whole <= LARGEST_INT, Fault::Range)?;
            return Ok(Token::Int(whole));
        }
        self.advance(1);
        let places = self.advance_while(|b| b.is_ascii_digit());
        ensure((1..=3).contains(&places.len()), Fault::Syntax)?;
        let part = digits(places) * 10_u64.pow(3 - places.len() as u32);
        Ok(Token::Decimal(
            whole.saturating_mul(1000).saturating_add(part),
        ))
    }

    /// An unclosed text ends with its line.
    fn text(&mut self) -> Result<Token> {
        self.advance(1);
        let mut text = Vec::new();
        let mut valid = true;
        loop {
            text.extend_from_slice(self.advance_while(|b| !matches!(b, b'"' | b'\\' | b'\n')));
            match self.rest {
                [b'"', ..] => {
                    self.advance(1);
                    ensure(valid, Fault::Syntax)?;
                    return String::from_utf8(text)
                        .map(Token::Text)
                        .map_err(|_| Fault::Syntax);
                }
                [b'\\', escaped, ..] if *escaped != b'\n' => {
                    match escaped {
                        b'"' | b'\\' => text.push(*escaped),
                        b'n' => text.push(b'\n'),
                        b't' => text.push(b'\t'),
                        _ => valid = false,
                    }
                    self.advance(2);
                }
                _ => {
                    self.advance_while(|b| b != b'\n');
                    return Err(Fault::Syntax);
                }
            }
        }
    }
}

impl Iterator for Statements<'_> {
    type Item = Result<Vec<Token>>;

    fn next(&mut self) -> Option<Self::Item> {
        self.skip_space();
        if self.rest.is_empty() {
            return None;
        }
        let mut tokens = Ok(Vec::new());
        while !self.rest.is_empty() {
            match (self.token(), &mut tokens) {
                (Ok(Token::Symbol(";")), _) => return Some(tokens),
                (Ok(token), Ok(tokens)) => tokens.push(token),
                (Err(fault), Ok(_)) => tokens = Err(fault),
                (_, Err(_)) => {}
            }
            self.skip_space();
        }
        // The last statement has no `;`.
        Some(tokens.and(Err(Fault::Syntax)))
    }
}

/// The number, or `u64::MAX` when it is too large.
fn digits(text: &[u8]) -> u64 {
    text.iter().fold(0_u64, |number, digit| {
        number
            .saturating_mul(10)
            .saturating_add(u64::from(digit - b'0'))
    })
}
