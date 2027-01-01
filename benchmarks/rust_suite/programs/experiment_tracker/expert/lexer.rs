//! Cuts a script into statements and those into tokens.

use crate::error::{Fault, Result};
use crate::number::{scan_number, Number};

const MAX_NAME: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Name(String),
    Number(Number),
    Text(String),
    Symbol(&'static str),
    End,
}

/// Longer symbols come before those that they start with.
const SYMBOLS: [&str; 17] = [
    "==", "!=", "<=", ">=", "(", ")", ",", ";", ".", "=", "<", ">", "+", "-", "*", "/", "~",
];

/// The statements of a script, each a list of tokens that `End` closes.
pub struct Statements<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Statements<'a> {
    pub fn new(data: &'a [u8]) -> Statements<'a> {
        Statements { data, at: 0 }
    }

    /// Goes over white space and comments.
    fn skip_space(&mut self) {
        while let Some(byte) = self.data.get(self.at) {
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' => self.at += 1,
                b'#' => self.skip_line(),
                _ => break,
            }
        }
    }

    fn skip_line(&mut self) {
        while self.data.get(self.at).is_some_and(|byte| *byte != b'\n') {
            self.at += 1;
        }
    }

    /// Reads a text and goes to the position after it, or to the end of its line.
    fn text(&mut self) -> Result<String> {
        self.at += 1;
        let mut out = Vec::new();
        let mut good = true;
        loop {
            match self.data.get(self.at) {
                None | Some(b'\n') => return Err(Fault::Syntax),
                Some(b'"') => {
                    self.at += 1;
                    break;
                }
                Some(b'\\') => {
                    self.at += 1;
                    match self.data.get(self.at) {
                        None | Some(b'\n') => return Err(Fault::Syntax),
                        Some(b'"') => out.push(b'"'),
                        Some(b'\\') => out.push(b'\\'),
                        Some(b'n') => out.push(b'\n'),
                        Some(b't') => out.push(b'\t'),
                        Some(_) => good = false,
                    }
                    self.at += 1;
                }
                Some(byte) => {
                    out.push(*byte);
                    self.at += 1;
                }
            }
        }
        match String::from_utf8(out) {
            Ok(text) if good => Ok(text),
            _ => Err(Fault::Syntax),
        }
    }

    /// Reads a token. After an error the position is where the search for `;` starts.
    fn token(&mut self) -> Result<Token> {
        self.skip_space();
        let rest = &self.data[self.at..];
        let Some(first) = rest.first() else {
            return Err(Fault::Syntax);
        };
        if *first == b'"' {
            return self.text().map(Token::Text);
        }
        let length = name_length(rest);
        if length > 0 {
            self.at += length;
            if length > MAX_NAME {
                return Err(Fault::Range);
            }
            let name = rest[..length].iter().map(|byte| char::from(*byte));
            return Ok(Token::Name(name.collect()));
        }
        if let Some((length, number)) = scan_number(rest) {
            self.at += length;
            return number.map(Token::Number);
        }
        let symbol = SYMBOLS.iter().find(|s| rest.starts_with(s.as_bytes()));
        self.at += symbol.map_or(1, |symbol| symbol.len());
        symbol.map(|s| Token::Symbol(s)).ok_or(Fault::Syntax)
    }

    /// Goes to the position after the next `;` outside of texts and comments.
    fn skip_statement(&mut self) {
        while let Some(byte) = self.data.get(self.at) {
            match byte {
                b'"' => {
                    let _ = self.text();
                }
                b'#' => self.skip_line(),
                b';' => {
                    self.at += 1;
                    return;
                }
                _ => self.at += 1,
            }
        }
    }
}

impl Iterator for Statements<'_> {
    type Item = Result<Vec<Token>>;

    fn next(&mut self) -> Option<Self::Item> {
        self.skip_space();
        if self.at >= self.data.len() {
            return None;
        }
        let mut tokens = Vec::new();
        loop {
            match self.token() {
                Ok(Token::Symbol(";")) => break,
                Ok(token) => tokens.push(token),
                Err(fault) => {
                    self.skip_statement();
                    return Some(Err(fault));
                }
            }
        }
        tokens.push(Token::End);
        Some(Ok(tokens))
    }
}

/// The length of the name that `data` starts with, or 0.
fn name_length(data: &[u8]) -> usize {
    let is_letter = |i: usize| data.get(i).is_some_and(u8::is_ascii_alphabetic);
    if !is_letter(0) && data.first() != Some(&b'_') {
        return 0;
    }
    let mut end = 1;
    while let Some(byte) = data.get(end) {
        let fits = match byte {
            b'/' => is_letter(end + 1),
            _ => byte.is_ascii_alphanumeric() || *byte == b'_',
        };
        if !fits {
            break;
        }
        end += 1;
    }
    end
}

/// Whether all of a text is a name.
pub fn is_name(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_NAME && name_length(text.as_bytes()) == text.len()
}
