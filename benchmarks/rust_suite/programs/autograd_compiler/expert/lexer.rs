//! Splits a source into tokens.

use crate::fault::{fail, Checked, Position};
use crate::numbers;

const KEYWORDS: [&str; 8] = ["dim", "const", "fn", "let", "var", "for", "in", "return"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Name,
    Keyword,
    Number { value: f64, whole: bool },
    Symbol,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Name => "name",
            Kind::Keyword => "keyword",
            Kind::Number { .. } => "number",
            Kind::Symbol => "symbol",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    pub at: Position,
}

pub fn tokenize(source: &str) -> Checked<Vec<Token<'_>>> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut line_start = 0;
    while let Some(&byte) = bytes.get(i) {
        let at = Position {
            line,
            column: i - line_start + 1,
        };
        let rest = &bytes[i..];
        let (kind, length) = match byte {
            b'\n' => {
                i += 1;
                line += 1;
                line_start = i;
                continue;
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
                continue;
            }
            b'#' => {
                i += rest.iter().take_while(|&&b| b != b'\n').count();
                continue;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let length = rest
                    .iter()
                    .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
                    .count();
                let keyword = KEYWORDS.contains(&&source[i..i + length]);
                (if keyword { Kind::Keyword } else { Kind::Name }, length)
            }
            b'0'..=b'9' => {
                let scanned = numbers::scan(rest).expect("it starts with a digit");
                let text = &source[i..i + scanned.length];
                let whole = scanned.whole;
                let Some(value) = numbers::value(text, whole) else {
                    return fail(at, "number is too large");
                };
                (Kind::Number { value, whole }, scanned.length)
            }
            _ if rest.starts_with(b"->") || rest.starts_with(b"..") => (Kind::Symbol, 2),
            _ if b"()[]{},;:=+-*/@".contains(&byte) => (Kind::Symbol, 1),
            33..=126 => return fail(at, format!("unexpected character `{}`", byte as char)),
            _ => return fail(at, "unexpected character"),
        };
        tokens.push(Token {
            kind,
            text: &source[i..i + length],
            at,
        });
        i += length;
    }
    Ok(tokens)
}
