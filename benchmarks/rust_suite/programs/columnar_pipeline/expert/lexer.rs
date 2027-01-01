//! Splits a script into statements, and those into tokens.

use crate::ast::Literal;
use crate::date;
use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// A name or a keyword.
    Word(String),
    Literal(Literal),
    Symbol(&'static str),
}

/// Longer symbols come before their prefixes.
const SYMBOLS: [&str; 16] = [
    "==", "!=", "<=", ">=", "<", ">", "=", "|", "(", ")", ",", "+", "-", "*", "/", "%",
];

pub struct Lexer<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Self {
        Lexer { text, pos: 0 }
    }

    /// The tokens of the next statement without its `;`, or `None` at the end
    /// of the script. After an error the rest of the statement is skipped.
    pub fn next_statement(&mut self) -> Option<Result<Vec<Token>>> {
        let mut tokens = Vec::new();
        let mut error = None;
        loop {
            self.skip_blanks();
            let Some(&byte) = self.rest().first() else {
                // A statement that has begun must end with `;`.
                let begun = error.is_some() || !tokens.is_empty();
                return begun.then_some(Err(Error::Syntax));
            };
            if byte == b';' {
                self.pos += 1;
                return Some(error.map_or(Ok(tokens), Err));
            }
            match self.token(byte) {
                Ok(token) => tokens.push(token),
                Err(e) => error = error.or(Some(e)),
            }
        }
    }

    fn rest(&self) -> &'a [u8] {
        &self.text.as_bytes()[self.pos..]
    }

    fn skip_blanks(&mut self) {
        loop {
            self.pos += count(self.rest(), |b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
            if !self.rest().starts_with(b"#") {
                return;
            }
            self.pos += count(self.rest(), |b| b != b'\n');
        }
    }

    /// Reads one token, or skips the characters that cannot be one.
    fn token(&mut self, byte: u8) -> Result<Token> {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let word = self.advance(|b| b.is_ascii_alphanumeric() || b == b'_');
                Ok(Token::Word(word.to_string()))
            }
            b'0'..=b'9' => self.number(),
            b'"' => self.string(),
            b'@' => {
                self.pos += 1;
                let text = self.advance(|b| b.is_ascii_digit() || b == b'-');
                let days = date::parse(text.as_bytes()).ok_or(Error::Syntax)?;
                Ok(Token::Literal(Literal::Date(days)))
            }
            _ => {
                let rest = &self.text[self.pos..];
                if let Some(symbol) = SYMBOLS.into_iter().find(|s| rest.starts_with(s)) {
                    self.pos += symbol.len();
                    return Ok(Token::Symbol(symbol));
                }
                self.pos += rest.chars().next().map_or(0, char::len_utf8);
                Err(Error::Syntax)
            }
        }
    }

    /// Moves over the bytes that `test` accepts, which are all ASCII.
    fn advance(&mut self, test: impl Fn(u8) -> bool) -> &'a str {
        let start = self.pos;
        self.pos += count(self.rest(), test);
        &self.text[start..self.pos]
    }

    fn number(&mut self) -> Result<Token> {
        let whole = self.advance(|b| b.is_ascii_digit());
        let whole = whole.parse::<i64>().map_err(|_| Error::Overflow);
        if !self.rest().starts_with(b".") {
            return Ok(Token::Literal(Literal::Int(whole?)));
        }
        self.pos += 1;
        let fraction = self.advance(|b| b.is_ascii_digit()).as_bytes();
        let hundredths = match *fraction {
            [tens] => i64::from(tens - b'0') * 10,
            [tens, ones] => i64::from(tens - b'0') * 10 + i64::from(ones - b'0'),
            _ => return Err(Error::Syntax),
        };
        let count = whole?
            .checked_mul(100)
            .and_then(|n| n.checked_add(hundredths));
        Ok(Token::Literal(Literal::Dec(count.ok_or(Error::Overflow)?)))
    }

    fn string(&mut self) -> Result<Token> {
        self.pos += 1;
        let mut text = String::new();
        let mut valid = true;
        loop {
            text.push_str(self.advance_text());
            match self.rest() {
                [b'"', ..] => {
                    self.pos += 1;
                    break;
                }
                [b'\\', escape, ..] if *escape != b'\n' => {
                    match escape {
                        b'"' => text.push('"'),
                        b'\\' => text.push('\\'),
                        b'n' => text.push('\n'),
                        b't' => text.push('\t'),
                        _ => valid = false,
                    }
                    self.pos += 1;
                    self.pos += self.text[self.pos..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8);
                }
                // The line or the script ends inside the text.
                rest => {
                    self.pos += count(rest, |b| b != b'\n');
                    return Err(Error::Syntax);
                }
            }
        }
        if valid {
            Ok(Token::Literal(Literal::Str(text)))
        } else {
            Err(Error::Syntax)
        }
    }

    fn advance_text(&mut self) -> &'a str {
        self.advance(|b| !matches!(b, b'"' | b'\\' | b'\n'))
    }
}

fn count(bytes: &[u8], test: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|b| test(**b)).count()
}
