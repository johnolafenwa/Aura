//! Turns tokens into a syntax tree by recursive descent.

use crate::fault::{fail, Checked, Position};
use crate::lexer::{tokenize, Kind, Token};
use crate::syntax::{
    Argument, Expr, ExprKind, Function, Item, Name, Operator, Parameter, Statement, StatementKind,
    Whole,
};

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    next: usize,
}

pub fn parse(source: &str) -> Checked<Vec<Item>> {
    let mut parser = Parser {
        tokens: tokenize(source)?,
        next: 0,
    };
    parser.program()
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<Token<'a>> {
        self.tokens.get(self.next).copied()
    }

    /// Whether the next token is this symbol or keyword.
    fn sees(&self, text: &str) -> bool {
        self.peek().is_some_and(|t| t.text == text)
    }

    fn accept(&mut self, text: &str) -> Option<Position> {
        let token = self.peek().filter(|t| t.text == text)?;
        self.next += 1;
        Some(token.at)
    }

    fn unexpected<T>(&self, what: &str) -> Checked<T> {
        match self.peek() {
            Some(token) => fail(token.at, format!("expected {what}, found `{}`", token.text)),
            None => {
                let end = self
                    .tokens
                    .last()
                    .map_or(Position { line: 1, column: 1 }, |t| Position {
                        line: t.at.line,
                        column: t.at.column + t.text.len(),
                    });
                fail(end, format!("expected {what}, found end of program"))
            }
        }
    }

    fn expect(&mut self, text: &str) -> Checked<Position> {
        match self.accept(text) {
            Some(at) => Ok(at),
            None => self.unexpected(&format!("`{text}`")),
        }
    }

    fn name(&mut self) -> Checked<Name> {
        match self.peek() {
            Some(token) if token.kind == Kind::Name => {
                self.next += 1;
                Ok(Name {
                    text: token.text.to_string(),
                    at: token.at,
                })
            }
            _ => self.unexpected("a name"),
        }
    }

    /// Items with commas between them, up to and with the symbol `end`.
    fn list<T>(&mut self, end: &str, item: fn(&mut Self) -> Checked<T>) -> Checked<Vec<T>> {
        let mut items = Vec::new();
        if self.accept(end).is_some() {
            return Ok(items);
        }
        loop {
            items.push(item(self)?);
            if self.accept(",").is_none() {
                self.expect(end)?;
                return Ok(items);
            }
        }
    }

    fn dims(&mut self) -> Checked<Vec<Name>> {
        self.expect("[")?;
        self.list("]", Self::name)
    }

    fn program(&mut self) -> Checked<Vec<Item>> {
        let mut items = Vec::new();
        while self.peek().is_some() {
            if self.accept("dim").is_some() {
                loop {
                    let name = self.name()?;
                    self.expect("=")?;
                    let size = self.whole()?;
                    items.push(Item::Dim { name, size });
                    if self.accept(",").is_none() {
                        break;
                    }
                }
                self.expect(";")?;
            } else if self.accept("const").is_some() {
                items.push(self.constant()?);
            } else if self.accept("fn").is_some() {
                items.push(Item::Function(self.function()?));
            } else {
                return self.unexpected("`dim`, `const` or `fn`");
            }
        }
        Ok(items)
    }

    fn constant(&mut self) -> Checked<Item> {
        let name = self.name()?;
        self.expect("=")?;
        let negative = self.accept("-").is_some();
        let Some(Kind::Number { value, .. }) = self.peek().map(|t| t.kind) else {
            return self.unexpected("a number");
        };
        self.next += 1;
        self.expect(";")?;
        let value = if negative { -value } else { value } as f32;
        Ok(Item::Const { name, value })
    }

    fn function(&mut self) -> Checked<Function> {
        let name = self.name()?;
        self.expect("(")?;
        let parameters = self.list(")", |parser| {
            let name = parser.name()?;
            parser.expect(":")?;
            let dims = parser.dims()?;
            Ok(Parameter { name, dims })
        })?;
        self.expect("->")?;
        Ok(Function {
            name,
            parameters,
            result: self.dims()?,
            body: self.block()?,
        })
    }

    fn block(&mut self) -> Checked<Vec<Statement>> {
        self.expect("{")?;
        let mut statements = Vec::new();
        while self.accept("}").is_none() {
            statements.push(self.statement()?);
        }
        Ok(statements)
    }

    fn statement(&mut self) -> Checked<Statement> {
        let Some(token) = self.peek() else {
            return self.unexpected("a statement");
        };
        let kind = match (token.kind, token.text) {
            (Kind::Keyword, "let" | "var") => {
                self.next += 1;
                let name = self.name()?;
                self.expect("=")?;
                let value = self.expression()?;
                self.expect(";")?;
                StatementKind::Define {
                    name,
                    variable: token.text == "var",
                    value,
                }
            }
            (Kind::Keyword, "for") => {
                self.next += 1;
                let name = self.name()?;
                self.expect("in")?;
                let from = self.whole()?;
                self.expect("..")?;
                let to = self.whole()?;
                let body = self.block()?;
                StatementKind::For {
                    name,
                    from,
                    to,
                    body,
                }
            }
            (Kind::Keyword, "return") => {
                self.next += 1;
                let value = self.expression()?;
                self.expect(";")?;
                StatementKind::Return(value)
            }
            (Kind::Name, _) => {
                let name = self.name()?;
                self.expect("=")?;
                let value = self.expression()?;
                self.expect(";")?;
                StatementKind::Assign { name, value }
            }
            _ => return self.unexpected("a statement"),
        };
        Ok(Statement { at: token.at, kind })
    }

    /// Takes the next token if it is one of these operators.
    fn operator(&mut self, choices: &[(&str, Operator)]) -> Option<(Operator, Position)> {
        choices
            .iter()
            .find_map(|&(text, operator)| self.accept(text).map(|at| (operator, at)))
    }

    fn binary(
        &mut self,
        choices: &[(&str, Operator)],
        part: fn(&mut Self) -> Checked<Expr>,
    ) -> Checked<Expr> {
        let mut left = part(self)?;
        while let Some((operator, at)) = self.operator(choices) {
            let right = part(self)?;
            left = Expr {
                at,
                kind: ExprKind::Operation(operator, Box::new(left), Box::new(right)),
            };
        }
        Ok(left)
    }

    fn expression(&mut self) -> Checked<Expr> {
        let choices = [("+", Operator::Add), ("-", Operator::Sub)];
        self.binary(&choices, Self::term)
    }

    fn term(&mut self) -> Checked<Expr> {
        let choices = [
            ("*", Operator::Mul),
            ("/", Operator::Div),
            ("@", Operator::Matmul),
        ];
        self.binary(&choices, Self::unary)
    }

    fn unary(&mut self) -> Checked<Expr> {
        if let Some(at) = self.accept("-") {
            let kind = ExprKind::Neg(Box::new(self.unary()?));
            return Ok(Expr { at, kind });
        }
        let mut value = self.primary()?;
        while let Some(at) = self.accept("[") {
            let dim = self.name()?;
            self.expect("=")?;
            let position = self.whole()?;
            self.expect("]")?;
            value = Expr {
                at,
                kind: ExprKind::Pick {
                    value: Box::new(value),
                    dim,
                    position,
                },
            };
        }
        Ok(value)
    }

    fn primary(&mut self) -> Checked<Expr> {
        if self.accept("(").is_some() {
            let value = self.expression()?;
            self.expect(")")?;
            return Ok(value);
        }
        let Some(token) = self.peek() else {
            return self.unexpected("an expression");
        };
        let kind = match token.kind {
            Kind::Number { value, whole } => {
                self.next += 1;
                ExprKind::Number {
                    text: token.text.to_string(),
                    value: value as f32,
                    whole,
                }
            }
            Kind::Name => {
                self.next += 1;
                let name = token.text.to_string();
                if self.accept("(").is_some() {
                    ExprKind::Call(name, self.list(")", Self::argument)?)
                } else {
                    ExprKind::Name(name)
                }
            }
            _ => return self.unexpected("an expression"),
        };
        Ok(Expr { at: token.at, kind })
    }

    fn argument(&mut self) -> Checked<Argument> {
        if self.sees("[") {
            let at = self.tokens[self.next].at;
            let names = self.dims()?;
            return Ok(Argument::Dims { at, names });
        }
        self.expression().map(Argument::Expr)
    }

    fn whole_binary(
        &mut self,
        choices: &[(&str, Operator)],
        part: fn(&mut Self) -> Checked<Whole>,
    ) -> Checked<Whole> {
        let mut left = part(self)?;
        while let Some((operator, at)) = self.operator(choices) {
            left = Whole::Operation {
                operator,
                at,
                left: Box::new(left),
                right: Box::new(part(self)?),
            };
        }
        Ok(left)
    }

    fn whole(&mut self) -> Checked<Whole> {
        let choices = [("+", Operator::Add), ("-", Operator::Sub)];
        self.whole_binary(&choices, Self::whole_term)
    }

    fn whole_term(&mut self) -> Checked<Whole> {
        let choices = [("*", Operator::Mul), ("/", Operator::Div)];
        self.whole_binary(&choices, Self::whole_factor)
    }

    fn whole_factor(&mut self) -> Checked<Whole> {
        if self.accept("(").is_some() {
            let value = self.whole()?;
            self.expect(")")?;
            return Ok(value);
        }
        match self.peek() {
            Some(Token {
                kind: Kind::Number { value, whole: true },
                text,
                ..
            }) => {
                self.next += 1;
                Ok(Whole::Number {
                    text: text.to_string(),
                    value: value as i64,
                })
            }
            Some(token) if token.kind == Kind::Name => self.name().map(Whole::Name),
            _ => self.unexpected("a whole number"),
        }
    }
}
