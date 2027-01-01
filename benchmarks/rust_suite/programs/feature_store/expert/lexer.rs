//! The tokens of the definition language. Commands of a script use them too.

use crate::calendar::{self, DAY, HOUR, MINUTE};
use crate::value;

const LONGEST_DURATION: i64 = 3_153_600_000;
const LARGEST_VERSION: i64 = 1_000_000;
const RESERVED: [&str; 7] = ["and", "or", "not", "is", "null", "true", "false"];
const SYMBOLS: [&str; 19] = [
    "==", "!=", "<=", ">=", "(", ")", "{", "}", ",", ";", ":", ".", "=", "<", ">", "+", "-", "*",
    "/",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Name(String),
    /// One of the words that are not names.
    Word(&'static str),
    Number(i64),
    Decimal(i64),
    Duration(i64),
    Time(i64),
    Version(i64),
    Text(String),
    Symbol(&'static str),
}

pub struct Tokens {
    pub tokens: Vec<(Token, usize)>,
    /// The line of the end of the file.
    pub last_line: usize,
}

struct Lexer<'a> {
    text: &'a str,
    at: usize,
    line: usize,
}

/// Reads all tokens, or gives the line of the first bad one.
pub fn tokenize(text: &str) -> Result<Tokens, usize> {
    let mut lexer = Lexer {
        text,
        at: 0,
        line: 1,
    };
    let mut tokens = Vec::new();
    while lexer.skip_space() {
        let token = lexer.next().ok_or(lexer.line)?;
        tokens.push((token, lexer.line));
    }
    Ok(Tokens {
        tokens,
        last_line: lexer.line,
    })
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Tells if some bytes look like `THH:MM:SS`.
fn is_time_of_day(text: &[u8]) -> bool {
    text.iter()
        .zip(b"T00:00:00")
        .all(|(byte, form)| match form {
            b'0' => byte.is_ascii_digit(),
            _ => byte == form,
        })
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a [u8] {
        &self.text.as_bytes()[self.at..]
    }

    /// Steps over white space and comments, and tells if a token follows.
    fn skip_space(&mut self) -> bool {
        while let Some(&byte) = self.rest().first() {
            match byte {
                b'\n' => self.line += 1,
                b' ' | b'\t' | b'\r' => {}
                b'#' => {
                    self.take_while(|byte| byte != b'\n');
                    continue;
                }
                _ => return true,
            }
            self.at += 1;
        }
        false
    }

    fn take_while(&mut self, accept: impl Fn(u8) -> bool) -> &'a str {
        let start = self.at;
        let length = self.rest().iter().take_while(|&&byte| accept(byte)).count();
        self.at += length;
        &self.text[start..self.at]
    }

    fn next(&mut self) -> Option<Token> {
        match self.rest()[0] {
            b'0'..=b'9' => self.number(),
            b'@' => self.time_or_version(),
            b'"' => self.quoted(),
            byte if is_word_byte(byte) => {
                let word = self.take_while(is_word_byte);
                let reserved = RESERVED.iter().find(|&&name| name == word);
                Some(match reserved {
                    Some(reserved) => Token::Word(reserved),
                    None => Token::Name(word.to_string()),
                })
            }
            _ => {
                let rest = &self.text[self.at..];
                let symbol = SYMBOLS.iter().find(|&&symbol| rest.starts_with(symbol))?;
                self.at += symbol.len();
                Some(Token::Symbol(symbol))
            }
        }
    }

    fn number(&mut self) -> Option<Token> {
        let digits = self.take_while(|byte| byte.is_ascii_digit());
        let token = match self.rest() {
            [b'.', b'0'..=b'9', ..] => {
                let start = self.at - digits.len();
                self.at += 1;
                self.take_while(|byte| byte.is_ascii_digit());
                let units = value::parse_decimal_digits(&self.text.as_bytes()[start..self.at])?;
                (units <= value::INPUT_LIMIT).then_some(Token::Decimal(units))?
            }
            [unit @ (b's' | b'm' | b'h' | b'd'), ..] => {
                let unit = match unit {
                    b's' => 1,
                    b'm' => MINUTE,
                    b'h' => HOUR,
                    _ => DAY,
                };
                self.at += 1;
                let seconds = value::parse_digits(digits.as_bytes())? * unit;
                (seconds <= LONGEST_DURATION).then_some(Token::Duration(seconds))?
            }
            _ => {
                let number = value::parse_digits(digits.as_bytes())?;
                (number <= value::INPUT_LIMIT).then_some(Token::Number(number))?
            }
        };
        let ends = !self.rest().first().is_some_and(|&byte| is_word_byte(byte));
        ends.then_some(token)
    }

    fn time_or_version(&mut self) -> Option<Token> {
        self.at += 1;
        let rest = self.rest();
        if let Some(time) = rest.get(..19).and_then(calendar::parse_time) {
            self.at += 19;
            return Some(Token::Time(time));
        }
        if let Some(time) = rest.get(..10).and_then(calendar::parse_date) {
            // A time of day that is out of range is not a name behind the date.
            if rest.get(10..19).is_some_and(is_time_of_day) {
                return None;
            }
            self.at += 10;
            return Some(Token::Time(time));
        }
        let digits = self.take_while(|byte| byte.is_ascii_digit());
        let version = value::parse_digits(digits.as_bytes())?;
        let valid = !self.rest().starts_with(b"-") && (1..=LARGEST_VERSION).contains(&version);
        valid.then_some(Token::Version(version))
    }

    fn quoted(&mut self) -> Option<Token> {
        self.at += 1;
        let mut text = String::new();
        loop {
            text.push_str(self.take_while(|byte| !matches!(byte, b'"' | b'\\' | b'\n')));
            match self.rest() {
                [b'"', ..] => break,
                [b'\\', escaped, ..] => text.push(match escaped {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'n' => '\n',
                    b't' => '\t',
                    _ => return None,
                }),
                _ => return None,
            }
            self.at += 2;
        }
        self.at += 1;
        Some(Token::Text(text))
    }
}
