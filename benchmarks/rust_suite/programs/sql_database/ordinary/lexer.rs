//! Splits a statement into tokens.

use crate::error::{Error, Result};

macro_rules! keywords {
    ($($variant:ident $text:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Keyword { $($variant),* }

        impl Keyword {
            fn find(word: &str) -> Option<Keyword> {
                match word {
                    $($text => Some(Keyword::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

keywords! {
    And "and", As "as", Asc "asc", Begin "begin", Between "between", By "by", Case "case",
    Cast "cast", Check "check", Checkpoint "checkpoint", Commit "commit", Create "create",
    Default "default", Delete "delete", Desc "desc", Distinct "distinct", Drop "drop",
    Else "else", End "end", Exists "exists", Explain "explain", From "from", Group "group",
    Having "having", In "in", Index "index", Insert "insert", Into "into", Is "is",
    Join "join", Key "key", Left "left", Like "like", Limit "limit", Not "not", Null "null",
    Offset "offset", On "on", Or "or", Order "order", Primary "primary", Rollback "rollback",
    Select "select", Set "set", Table "table", Then "then", Union "union", Unique "unique",
    Update "update", Values "values", When "when", Where "where",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    LeftParen,
    RightParen,
    Comma,
    Dot,
    Semicolon,
    Star,
    Plus,
    Minus,
    Slash,
    Percent,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Concat,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Keyword(Keyword),
    /// In lower case.
    Name(String),
    Integer(i64),
    Decimal(i64),
    Text(String),
    Symbol(Symbol),
    End,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokenKind,
    /// The byte offset of the token in the statement.
    pub start: usize,
}

/// The tokens of `source`, closed by an `End` token.
pub fn tokenize(source: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer {
        source,
        position: 0,
    };
    let mut tokens = Vec::new();
    loop {
        lexer.skip_blanks();
        let start = lexer.position;
        let kind = lexer.next_kind()?;
        let done = kind == TokenKind::End;
        tokens.push(Token { kind, start });
        if done {
            return Ok(tokens);
        }
    }
}

struct Lexer<'a> {
    source: &'a str,
    position: usize,
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.source.as_bytes().get(self.position + ahead).copied()
    }

    /// Consumes bytes while `accept` holds and returns them.
    fn take_while(&mut self, accept: impl Fn(u8) -> bool) -> &str {
        let start = self.position;
        while self.peek(0).is_some_and(&accept) {
            self.position += 1;
        }
        &self.source[start..self.position]
    }

    fn skip_blanks(&mut self) {
        loop {
            self.take_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
            if self.peek(0) == Some(b'-') && self.peek(1) == Some(b'-') {
                self.take_while(|b| b != b'\n');
            } else {
                return;
            }
        }
    }

    fn next_kind(&mut self) -> Result<TokenKind> {
        match self.peek(0) {
            None => Ok(TokenKind::End),
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') => {
                let word = self
                    .take_while(|b| b.is_ascii_alphanumeric() || b == b'_')
                    .to_ascii_lowercase();
                Ok(match Keyword::find(&word) {
                    Some(keyword) => TokenKind::Keyword(keyword),
                    None => TokenKind::Name(word),
                })
            }
            Some(b'0'..=b'9') => self.number(),
            Some(b'\'') => self.text(),
            Some(byte) => self.symbol(byte).map(TokenKind::Symbol),
        }
    }

    fn number(&mut self) -> Result<TokenKind> {
        let digit = |b: u8| b.is_ascii_digit();
        let whole: Option<i64> = self.take_while(digit).parse().ok();
        if self.peek(0) != Some(b'.') || !self.peek(1).is_some_and(digit) {
            return whole.map(TokenKind::Integer).ok_or(Error::Overflow);
        }
        self.position += 1;
        let fraction = self.take_while(digit).as_bytes();
        let hundredths = match fraction {
            [tenths] => (tenths - b'0') as i64 * 10,
            [tenths, ones] => (tenths - b'0') as i64 * 10 + (ones - b'0') as i64,
            _ => return Err(Error::Syntax),
        };
        whole
            .and_then(|w| w.checked_mul(100)?.checked_add(hundredths))
            .map(TokenKind::Decimal)
            .ok_or(Error::Overflow)
    }

    fn text(&mut self) -> Result<TokenKind> {
        let mut text = String::new();
        loop {
            self.position += 1;
            text.push_str(self.take_while(|b| b != b'\''));
            if self.peek(0).is_none() {
                return Err(Error::Syntax);
            }
            self.position += 1;
            if self.peek(0) != Some(b'\'') {
                return Ok(TokenKind::Text(text));
            }
            text.push('\'');
        }
    }

    fn symbol(&mut self, byte: u8) -> Result<Symbol> {
        let (symbol, length) = match (byte, self.peek(1)) {
            (b'!', Some(b'=')) | (b'<', Some(b'>')) => (Symbol::NotEqual, 2),
            (b'<', Some(b'=')) => (Symbol::LessEqual, 2),
            (b'>', Some(b'=')) => (Symbol::GreaterEqual, 2),
            (b'|', Some(b'|')) => (Symbol::Concat, 2),
            (b'(', _) => (Symbol::LeftParen, 1),
            (b')', _) => (Symbol::RightParen, 1),
            (b',', _) => (Symbol::Comma, 1),
            (b'.', _) => (Symbol::Dot, 1),
            (b';', _) => (Symbol::Semicolon, 1),
            (b'*', _) => (Symbol::Star, 1),
            (b'+', _) => (Symbol::Plus, 1),
            (b'-', _) => (Symbol::Minus, 1),
            (b'/', _) => (Symbol::Slash, 1),
            (b'%', _) => (Symbol::Percent, 1),
            (b'=', _) => (Symbol::Equal, 1),
            (b'<', _) => (Symbol::Less, 1),
            (b'>', _) => (Symbol::Greater, 1),
            _ => return Err(Error::Syntax),
        };
        self.position += length;
        Ok(symbol)
    }
}
