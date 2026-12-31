//! The tokens of rules and commands, and a cursor over them.

use crate::kinds::Kind;

/// A line breaks the grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrong;

pub type Parsed<T> = Result<T, Wrong>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Word(String),
    Text(String),
    /// A number as it was written.
    Number(String),
    Comma,
}

/// The tokens of a line up to its comment.
fn split(line: &str) -> Parsed<Vec<Token>> {
    let bytes = line.as_bytes();
    let digits = |from: usize| {
        let end = bytes[from..].iter().position(|b| !b.is_ascii_digit());
        end.map_or(bytes.len(), |end| from + end)
    };
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b' ' | b'\t' | b'\r' => at += 1,
            b'#' => break,
            b',' => {
                tokens.push(Token::Comma);
                at += 1;
            }
            b'"' => {
                let (text, end) = quoted(line, at + 1)?;
                tokens.push(Token::Text(text));
                at = end;
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let end = bytes[at..]
                    .iter()
                    .position(|b| !b.is_ascii_alphanumeric() && *b != b'_')
                    .map_or(bytes.len(), |end| at + end);
                tokens.push(Token::Word(line[at..end].to_owned()));
                at = end;
            }
            b'-' | b'0'..=b'9' => {
                let first = at + usize::from(byte == b'-');
                let mut end = digits(first);
                if end == first {
                    return Err(Wrong);
                }
                if bytes.get(end) == Some(&b'.') && digits(end + 1) > end + 1 {
                    end = digits(end + 1);
                }
                if bytes.get(end) == Some(&b'e') {
                    let sign = matches!(bytes.get(end + 1), Some(b'+' | b'-'));
                    let exponent = end + 1 + usize::from(sign);
                    if exponent <= bytes.len() && digits(exponent) > exponent {
                        end = digits(exponent);
                    }
                }
                tokens.push(Token::Number(line[at..end].to_owned()));
                at = end;
            }
            _ => return Err(Wrong),
        }
    }
    Ok(tokens)
}

/// The text that starts at `start`, after its quote, and where it ends.
fn quoted(line: &str, start: usize) -> Parsed<(String, usize)> {
    let mut text = String::new();
    let mut chars = line[start..].char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Ok((text, start + at + 1)),
            '\\' => text.push(match chars.next() {
                Some((_, '"')) => '"',
                Some((_, '\\')) => '\\',
                Some((_, 'n')) => '\n',
                Some((_, 't')) => '\t',
                _ => return Err(Wrong),
            }),
            c => text.push(c),
        }
    }
    Err(Wrong)
}

/// Reads the tokens of a line in order.
pub struct Tokens {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
}

impl Tokens {
    pub fn of(line: &str) -> Parsed<Tokens> {
        let tokens = split(line)?.into_iter().peekable();
        Ok(Tokens { tokens })
    }

    pub fn is_empty(&mut self) -> bool {
        self.tokens.peek().is_none()
    }

    pub fn end(&mut self) -> Parsed<()> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(Wrong)
        }
    }

    pub fn word(&mut self) -> Parsed<String> {
        match self.tokens.next() {
            Some(Token::Word(word)) => Ok(word),
            _ => Err(Wrong),
        }
    }

    pub fn text(&mut self) -> Parsed<String> {
        match self.tokens.next() {
            Some(Token::Text(text)) => Ok(text),
            _ => Err(Wrong),
        }
    }

    pub fn number(&mut self) -> Parsed<String> {
        match self.tokens.next() {
            Some(Token::Number(number)) => Ok(number),
            _ => Err(Wrong),
        }
    }

    /// One or more digits that fit 64 bits.
    pub fn integer(&mut self) -> Parsed<u64> {
        let number = self.number()?;
        let number: i64 = number.parse().map_err(|_| Wrong)?;
        number.try_into().map_err(|_| Wrong)
    }

    pub fn kind(&mut self) -> Parsed<Kind> {
        Kind::from_name(&self.word()?).ok_or(Wrong)
    }

    /// Takes this word if it is the next token.
    pub fn accept(&mut self, word: &str) -> bool {
        self.tokens
            .next_if(|token| matches!(token, Token::Word(found) if found == word))
            .is_some()
    }

    pub fn expect(&mut self, word: &str) -> Parsed<()> {
        if self.accept(word) {
            Ok(())
        } else {
            Err(Wrong)
        }
    }

    pub fn comma(&mut self) -> bool {
        self.tokens.next_if_eq(&Token::Comma).is_some()
    }

    /// One or more items with commas between them.
    pub fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        let mut items = vec![item(self)?];
        while self.comma() {
            items.push(item(self)?);
        }
        Ok(items)
    }
}
