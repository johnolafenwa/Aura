//! The parser's basics and expressions.

use crate::ast::{Arithmetic, Compare, Expr};
use crate::lexer::{self, Kind, Token};
use crate::value::Value;
use std::rc::Rc;

/// How many brackets, calls, `not`s and signs can stand around a part of an expression.
const DEEPEST: usize = 50;

/// The line of the first token that does not fit.
#[derive(Clone, Copy, Debug)]
pub struct Syntax(pub usize);

pub type Parsed<T> = Result<T, Syntax>;

pub struct Parser<'a> {
    pub tokens: &'a [Token],
    pub at: usize,
    /// The line of an error at the end.
    pub last_line: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token], at: usize, last_line: usize) -> Parser<'a> {
        Parser {
            tokens,
            at,
            last_line,
            depth: 0,
        }
    }

    pub fn kind(&self) -> Option<&'a Kind> {
        self.tokens.get(self.at).map(|token| &token.kind)
    }

    /// The error at the token `at`.
    pub fn error_at(&self, at: usize) -> Syntax {
        Syntax(
            self.tokens
                .get(at)
                .map_or(self.last_line, |token| token.line),
        )
    }

    pub fn error<T>(&self) -> Parsed<T> {
        Err(self.error_at(self.at))
    }

    pub fn symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.kind(), Some(Kind::Symbol(s)) if *s == symbol);
        self.at += usize::from(found);
        found
    }

    pub fn expect(&mut self, symbol: &str) -> Parsed<()> {
        if self.symbol(symbol) {
            Ok(())
        } else {
            self.error()
        }
    }

    /// Whether the next token is this name, which is then taken.
    pub fn word(&mut self, word: &str) -> bool {
        let found = self.next_is(word);
        self.at += usize::from(found);
        found
    }

    pub fn next_is(&self, word: &str) -> bool {
        matches!(self.kind(), Some(Kind::Name(name)) if name == word)
    }

    pub fn expect_word(&mut self, word: &str) -> Parsed<()> {
        if self.word(word) {
            Ok(())
        } else {
            self.error()
        }
    }

    pub fn name(&mut self) -> Parsed<String> {
        let Some(Kind::Name(name)) = self.kind() else {
            return self.error();
        };
        self.at += 1;
        Ok(name.clone())
    }

    pub fn whole(&mut self) -> Parsed<i64> {
        let Some(Kind::Whole(whole)) = self.kind() else {
            return self.error();
        };
        self.at += 1;
        Ok(*whole)
    }

    /// A text or block as it is.
    pub fn text(&mut self) -> Parsed<String> {
        let Some(Kind::Text(text) | Kind::Block(text)) = self.kind() else {
            return self.error();
        };
        self.at += 1;
        Ok(text.clone())
    }

    pub fn expression(&mut self) -> Parsed<Expr> {
        let mut left = self.conjunction()?;
        while self.word("or") {
            let right = self.conjunction()?;
            left = Expr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Parsed<Expr> {
        let mut left = self.negation()?;
        while self.word("and") {
            let right = self.negation()?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    /// Reads one level deeper, which fails at the current token if that is too deep.
    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn check_depth(&self) -> Parsed<()> {
        if self.depth >= DEEPEST {
            return self.error();
        }
        Ok(())
    }

    fn negation(&mut self) -> Parsed<Expr> {
        if !self.next_is("not") {
            return self.comparison();
        }
        self.check_depth()?;
        self.at += 1;
        let inner = self.deeper(Self::negation)?;
        Ok(Expr::Not(Box::new(inner)))
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let left = self.sum()?;
        for (symbol, compare) in [
            ("==", Compare::Equal),
            ("!=", Compare::NotEqual),
            ("<", Compare::Less),
            ("<=", Compare::LessEqual),
            (">", Compare::Greater),
            (">=", Compare::GreaterEqual),
        ] {
            if self.symbol(symbol) {
                let right = self.sum()?;
                return Ok(Expr::Compare(compare, Box::new(left), Box::new(right)));
            }
        }
        Ok(left)
    }

    fn sum(&mut self) -> Parsed<Expr> {
        let mut left = self.product()?;
        loop {
            let operator = if self.symbol("+") {
                Arithmetic::Add
            } else if self.symbol("-") {
                Arithmetic::Subtract
            } else {
                return Ok(left);
            };
            let right = self.product()?;
            left = Expr::Arithmetic(operator, Box::new(left), Box::new(right));
        }
    }

    fn product(&mut self) -> Parsed<Expr> {
        let mut left = self.unary()?;
        loop {
            let operator = if self.symbol("*") {
                Arithmetic::Multiply
            } else if self.symbol("/") {
                Arithmetic::Divide
            } else if self.symbol("%") {
                Arithmetic::Modulo
            } else {
                return Ok(left);
            };
            let right = self.unary()?;
            left = Expr::Arithmetic(operator, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Parsed<Expr> {
        self.check_depth()?;
        if self.symbol("-") {
            let inner = self.deeper(Self::unary)?;
            return Ok(Expr::Negate(Box::new(inner)));
        }
        let mut value = self.atom()?;
        loop {
            if self.symbol(".") {
                value = Expr::Field(Box::new(value), self.name()?);
            } else if self.symbol("[") {
                let index = self.deeper(Self::expression)?;
                self.expect("]")?;
                value = Expr::Index(Box::new(value), Box::new(index));
            } else {
                return Ok(value);
            }
        }
    }

    fn atom(&mut self) -> Parsed<Expr> {
        let Some(kind) = self.kind() else {
            return self.error();
        };
        let start = self.at;
        self.at += 1;
        match kind {
            Kind::Whole(whole) => Ok(Expr::Literal(Value::Int(*whole))),
            Kind::Real(real) => Ok(Expr::Literal(Value::Float(*real))),
            Kind::Text(text) | Kind::Block(text) => {
                template(text).ok_or_else(|| self.error_at(start))
            }
            Kind::Name(name) => match name.as_str() {
                "true" => Ok(Expr::Literal(Value::Bool(true))),
                "false" => Ok(Expr::Literal(Value::Bool(false))),
                "null" => Ok(Expr::Literal(Value::Null)),
                "and" | "or" | "not" => Err(self.error_at(start)),
                _ if self.symbol("(") => {
                    let args = self.deeper(|p| p.items(")"))?;
                    Ok(Expr::Call(name.clone(), None, args))
                }
                _ => Ok(Expr::Name(name.clone(), 0)),
            },
            Kind::Symbol("(") => {
                let inner = self.deeper(Self::expression)?;
                self.expect(")")?;
                Ok(inner)
            }
            Kind::Symbol("[") => Ok(Expr::List(self.deeper(|p| p.items("]"))?)),
            Kind::Symbol("{") => Ok(Expr::Object(self.deeper(Self::entries)?)),
            Kind::Symbol(_) => Err(self.error_at(start)),
        }
    }

    /// Expressions with commas between them, up to and with the closing symbol.
    fn items(&mut self, close: &str) -> Parsed<Vec<Expr>> {
        let mut items = Vec::new();
        if self.symbol(close) {
            return Ok(items);
        }
        loop {
            items.push(self.expression()?);
            if !self.symbol(",") {
                self.expect(close)?;
                return Ok(items);
            }
        }
    }

    fn entries(&mut self) -> Parsed<Vec<(Rc<str>, Expr)>> {
        let mut entries: Vec<(Rc<str>, Expr)> = Vec::new();
        if self.symbol("}") {
            return Ok(entries);
        }
        loop {
            let key = match self.kind() {
                Some(Kind::Name(key) | Kind::Text(key)) => key,
                _ => return self.error(),
            };
            if entries.iter().any(|(earlier, _)| **earlier == **key) {
                return self.error();
            }
            self.at += 1;
            self.expect(":")?;
            entries.push((Rc::from(key.as_str()), self.expression()?));
            if !self.symbol(",") {
                self.expect("}")?;
                return Ok(entries);
            }
        }
    }
}

/// The expression for a text, which is a template if it has `{{`.
fn template(text: &str) -> Option<Expr> {
    if !text.contains("{{") {
        return Some(Expr::Literal(Value::text(text)));
    }
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        if !before.is_empty() {
            parts.push(Expr::Literal(Value::text(before)));
        }
        let (inside, after) = after.split_once("}}")?;
        let tokens = lexer::template_tokens(inside).ok()?;
        let mut parser = Parser::new(&tokens, 0, 0);
        parts.push(parser.expression().ok()?);
        if parser.at < tokens.len() {
            return None;
        }
        rest = after;
    }
    if !rest.is_empty() {
        parts.push(Expr::Literal(Value::text(rest)));
    }
    Some(Expr::Template(parts))
}
