//! Cuts a script into tokens.

use crate::value::number;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Name(String),
    Whole(i64),
    Real(f64),
    Text(String),
    Block(String),
    Symbol(&'static str),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub line: usize,
}

/// Longer symbols come first, so the first that fits is the longest.
const SYMBOLS: [&str; 22] = [
    "==", "!=", "<=", ">=", "{", "}", "[", "]", "(", ")", ",", ";", ":", ".", "=", "<", ">", "+",
    "-", "*", "/", "%",
];

fn starts_name(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn in_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// All tokens of a script, or the line in which the first bad one starts.
pub fn tokens(source: &str) -> Result<Vec<Token>, usize> {
    cut(source, false)
}

/// The tokens of an expression in a template, which has no blocks and comments.
pub fn template_tokens(source: &str) -> Result<Vec<Token>, usize> {
    cut(source, true)
}

fn cut(source: &str, in_template: bool) -> Result<Vec<Token>, usize> {
    let mut lexer = Lexer {
        source,
        bytes: source.as_bytes(),
        at: 0,
        line: 1,
        in_template,
    };
    let mut tokens = Vec::new();
    loop {
        lexer.skip_blanks();
        if lexer.at == source.len() {
            return Ok(tokens);
        }
        let line = lexer.line;
        let kind = lexer.token().ok_or(line)?;
        tokens.push(Token { kind, line });
    }
}

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    at: usize,
    line: usize,
    in_template: bool,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_while(&mut self, wanted: fn(u8) -> bool) {
        while self.peek().is_some_and(wanted) {
            self.at += 1;
        }
    }

    fn skip_blanks(&mut self) {
        while let Some(byte) = self.peek() {
            match byte {
                b'\n' => self.line += 1,
                b' ' | b'\t' | b'\r' => {}
                b'#' if !self.in_template => {
                    self.skip_while(|b| b != b'\n');
                    continue;
                }
                _ => return,
            }
            self.at += 1;
        }
    }

    fn token(&mut self) -> Option<Kind> {
        let start = self.at;
        let byte = self.bytes[start];
        if starts_name(byte) {
            self.skip_while(in_name);
            return Some(Kind::Name(self.source[start..self.at].to_string()));
        }
        if byte.is_ascii_digit() {
            return self.number();
        }
        if byte == b'"' {
            return self.text();
        }
        let rest = &self.bytes[start..];
        if rest.starts_with(b"<<") && rest.get(2).copied().is_some_and(starts_name) {
            return if self.in_template { None } else { self.block() };
        }
        let symbol = SYMBOLS
            .into_iter()
            .find(|symbol| rest.starts_with(symbol.as_bytes()))?;
        self.at += symbol.len();
        Some(Kind::Symbol(symbol))
    }

    fn number(&mut self) -> Option<Kind> {
        let start = self.at;
        self.skip_while(|b| b.is_ascii_digit());
        if self.peek() == Some(b'.')
            && self
                .bytes
                .get(self.at + 1)
                .is_some_and(|b| b.is_ascii_digit())
        {
            self.at += 1;
            self.skip_while(|b| b.is_ascii_digit());
            if self.peek().is_some_and(in_name) {
                return None;
            }
            let float: f64 = self.source[start..self.at].parse().ok()?;
            return number(float).map(Kind::Real);
        }
        let digits = &self.source[start..self.at];
        let unit = self.at;
        self.skip_while(in_name);
        let factor = match &self.source[unit..self.at] {
            "" | "ms" => 1,
            "s" => 1000,
            "m" => 60000,
            _ => return None,
        };
        let whole: i64 = digits.parse().ok()?;
        whole.checked_mul(factor).map(Kind::Whole)
    }

    fn text(&mut self) -> Option<Kind> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            self.skip_while(|b| !matches!(b, b'"' | b'\\' | b'\n'));
            out.push_str(&self.source[start..self.at]);
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    return Some(Kind::Text(out));
                }
                b'\\' => {
                    out.push(match self.bytes.get(self.at + 1)? {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'n' => '\n',
                        b't' => '\t',
                        _ => return None,
                    });
                    self.at += 2;
                }
                _ => return None,
            }
        }
    }

    fn block(&mut self) -> Option<Kind> {
        self.at += 2;
        let start = self.at;
        self.skip_while(in_name);
        let name = &self.source[start..self.at];
        if self.peek()? != b'\n' {
            return None;
        }
        self.at += 1;
        self.line += 1;
        let body = self.at;
        loop {
            let rest = &self.source[self.at..];
            if let Some(after) = rest.strip_prefix(name) {
                if !after.bytes().next().is_some_and(in_name) {
                    let text = self.source[body..self.at].to_string();
                    self.at += name.len();
                    return Some(Kind::Block(text));
                }
            }
            self.at += rest.find('\n')? + 1;
            self.line += 1;
        }
    }
}
