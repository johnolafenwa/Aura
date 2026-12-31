//! A recursive descent parser for one statement.

use crate::ast::*;
use crate::error::{Error, Result};
use crate::lexer::Token;

const KEYWORDS: [&str; 10] = [
    "and", "or", "not", "in", "between", "is", "null", "true", "false", "as",
];

pub fn parse_statement(tokens: Vec<Token>) -> Result<Statement> {
    let mut parser = Parser { tokens, pos: 0 };
    let statement = parser.statement()?;
    if parser.pos == parser.tokens.len() {
        Ok(statement)
    } else {
        Err(Error::Syntax)
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn word_at(&self, ahead: usize) -> Option<&str> {
        match self.tokens.get(self.pos + ahead) {
            Some(Token::Word(word)) => Some(word),
            _ => None,
        }
    }

    fn accept(&mut self, token: &Token) -> bool {
        let found = self.peek() == Some(token);
        self.pos += usize::from(found);
        found
    }

    fn accept_symbol(&mut self, symbol: &'static str) -> bool {
        self.accept(&Token::Symbol(symbol))
    }

    fn accept_word(&mut self, word: &str) -> bool {
        let found = self.word_at(0) == Some(word);
        self.pos += usize::from(found);
        found
    }

    fn expect_symbol(&mut self, symbol: &'static str) -> Result<()> {
        if self.accept_symbol(symbol) {
            Ok(())
        } else {
            Err(Error::Syntax)
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<()> {
        if self.accept_word(word) {
            Ok(())
        } else {
            Err(Error::Syntax)
        }
    }

    fn next(&mut self) -> Result<Token> {
        let token = self.tokens.get(self.pos).cloned().ok_or(Error::Syntax)?;
        self.pos += 1;
        Ok(token)
    }

    fn at_name(&self) -> bool {
        self.word_at(0)
            .is_some_and(|word| !KEYWORDS.contains(&word))
    }

    fn name(&mut self) -> Result<String> {
        match self.next()? {
            Token::Word(word) if !KEYWORDS.contains(&word.as_str()) => Ok(word),
            _ => Err(Error::Syntax),
        }
    }

    fn text(&mut self) -> Result<String> {
        match self.next()? {
            Token::Literal(Literal::Str(text)) => Ok(text),
            _ => Err(Error::Syntax),
        }
    }

    fn int(&mut self) -> Result<i64> {
        match self.next()? {
            Token::Literal(Literal::Int(value)) => Ok(value),
            _ => Err(Error::Syntax),
        }
    }

    /// One or more items with commas between them.
    fn list<T>(&mut self, item: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut items = vec![item(self)?];
        while self.accept_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn statement(&mut self) -> Result<Statement> {
        let Token::Word(verb) = self.next()? else {
            return Err(Error::Syntax);
        };
        match verb.as_str() {
            "read" => {
                let file = self.text()?;
                self.expect_symbol("(")?;
                let fields = self.list(|p| {
                    Ok(FieldDef {
                        name: p.name()?,
                        type_name: p.name()?,
                        required: p.accept_word("required"),
                    })
                })?;
                self.expect_symbol(")")?;
                self.expect_word("as")?;
                Ok(Statement::Read {
                    file,
                    fields,
                    table: self.name()?,
                })
            }
            "write" => {
                let table = self.name()?;
                self.expect_word("to")?;
                let file = self.text()?;
                let group = if self.accept_word("group") {
                    Some(self.int()?)
                } else {
                    None
                };
                Ok(Statement::Write { table, file, group })
            }
            "open" => {
                let file = self.text()?;
                self.expect_word("as")?;
                Ok(Statement::Open {
                    file,
                    table: self.name()?,
                })
            }
            "let" => {
                let table = self.name()?;
                self.expect_symbol("=")?;
                Ok(Statement::Let {
                    table,
                    pipeline: self.pipeline()?,
                })
            }
            "show" => Ok(Statement::Show(self.pipeline()?)),
            "save" => {
                let pipeline = self.pipeline()?;
                self.expect_word("to")?;
                Ok(Statement::Save {
                    pipeline,
                    file: self.text()?,
                })
            }
            "stats" => Ok(Statement::Stats(self.name()?)),
            "counters" => Ok(Statement::Counters),
            _ => Err(Error::Syntax),
        }
    }

    fn pipeline(&mut self) -> Result<Pipeline> {
        self.expect_word("from")?;
        let source = self.name()?;
        let mut stages = Vec::new();
        while self.accept_symbol("|") {
            stages.push(self.stage()?);
        }
        Ok(Pipeline { source, stages })
    }

    fn stage(&mut self) -> Result<Stage> {
        let Token::Word(verb) = self.next()? else {
            return Err(Error::Syntax);
        };
        match verb.as_str() {
            "where" => Ok(Stage::Where(self.expr()?)),
            "select" => Ok(Stage::Select(self.list(Self::select_item)?)),
            "derive" => Ok(Stage::Derive(self.assignments()?)),
            "join" => {
                let kind = self.join_kind();
                let table = self.name()?;
                self.expect_word("on")?;
                let on = self.list(|p| {
                    let left = p.name()?;
                    p.expect_symbol("==")?;
                    Ok((left, p.name()?))
                })?;
                Ok(Stage::Join { kind, table, on })
            }
            "group" => {
                let keys = self.list(Self::name)?;
                self.expect_word("agg")?;
                Ok(Stage::Group {
                    keys,
                    aggregates: self.assignments()?,
                })
            }
            "agg" => Ok(Stage::Agg(self.assignments()?)),
            "sort" => Ok(Stage::Sort(self.list(Self::sort_key)?)),
            "limit" => {
                let count = self.int()?;
                let offset = if self.accept_word("offset") {
                    self.int()?
                } else {
                    0
                };
                Ok(Stage::Limit { count, offset })
            }
            "distinct" => {
                let names = if self.at_name() {
                    self.list(Self::name)?
                } else {
                    Vec::new()
                };
                Ok(Stage::Distinct(names))
            }
            "window" => {
                let by = if self.accept_word("by") {
                    self.list(Self::name)?
                } else {
                    Vec::new()
                };
                let order = if self.accept_word("order") {
                    self.list(Self::sort_key)?
                } else {
                    Vec::new()
                };
                self.expect_word("derive")?;
                Ok(Stage::Window {
                    by,
                    order,
                    derive: self.assignments()?,
                })
            }
            "union" => Ok(Stage::Union(self.name()?)),
            _ => Err(Error::Syntax),
        }
    }

    /// `left`, `semi` and `anti` are not reserved, so `join left on ...` joins
    /// a table called `left`.
    fn join_kind(&mut self) -> JoinKind {
        let kind = match self.word_at(0) {
            Some("left") => JoinKind::Left,
            Some("semi") => JoinKind::Semi,
            Some("anti") => JoinKind::Anti,
            _ => return JoinKind::Inner,
        };
        if self.word_at(1) == Some("on") && self.word_at(2) != Some("on") {
            return JoinKind::Inner;
        }
        self.pos += 1;
        kind
    }

    fn sort_key(&mut self) -> Result<SortKey> {
        Ok(SortKey {
            name: self.name()?,
            descending: self.accept_word("desc"),
        })
    }

    fn assignments(&mut self) -> Result<Vec<Named>> {
        self.list(|p| {
            let name = p.name()?;
            p.expect_symbol("=")?;
            Ok(Named {
                name,
                expr: p.expr()?,
            })
        })
    }

    fn select_item(&mut self) -> Result<Named> {
        let expr = self.expr()?;
        if self.accept_word("as") {
            return Ok(Named {
                name: self.name()?,
                expr,
            });
        }
        match expr {
            Expr::Name(name) => Ok(Named {
                name: name.clone(),
                expr: Expr::Name(name),
            }),
            _ => Err(Error::Syntax),
        }
    }

    fn expr(&mut self) -> Result<Expr> {
        let mut left = self.conjunction()?;
        while self.accept_word("or") {
            left = Expr::Or(Box::new(left), Box::new(self.conjunction()?));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Expr> {
        let mut left = self.negation()?;
        while self.accept_word("and") {
            left = Expr::And(Box::new(left), Box::new(self.negation()?));
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Expr> {
        if self.accept_word("not") {
            return Ok(Expr::Not(Box::new(self.negation()?)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr> {
        let left = self.sum()?;
        let op = match self.peek() {
            Some(Token::Symbol("==")) => CompareOp::Eq,
            Some(Token::Symbol("!=")) => CompareOp::Ne,
            Some(Token::Symbol("<")) => CompareOp::Lt,
            Some(Token::Symbol("<=")) => CompareOp::Le,
            Some(Token::Symbol(">")) => CompareOp::Gt,
            Some(Token::Symbol(">=")) => CompareOp::Ge,
            _ => return self.word_comparison(left),
        };
        self.pos += 1;
        Ok(Expr::Compare(op, Box::new(left), Box::new(self.sum()?)))
    }

    /// `is null`, `in` and `between`, if one of them follows.
    fn word_comparison(&mut self, left: Expr) -> Result<Expr> {
        let (test, negated) = if self.accept_word("is") {
            let negated = self.accept_word("not");
            self.expect_word("null")?;
            (Expr::IsNull(Box::new(left)), negated)
        } else {
            let negated = self.accept_word("not");
            if self.accept_word("in") {
                self.expect_symbol("(")?;
                let items = self.list(Self::literal)?;
                self.expect_symbol(")")?;
                (Expr::In(Box::new(left), items), negated)
            } else if self.accept_word("between") {
                let low = self.sum()?;
                self.expect_word("and")?;
                (
                    Expr::Between(Box::new(left), Box::new(low), Box::new(self.sum()?)),
                    negated,
                )
            } else if negated {
                return Err(Error::Syntax);
            } else {
                return Ok(left);
            }
        };
        Ok(if negated {
            Expr::Not(Box::new(test))
        } else {
            test
        })
    }

    fn literal(&mut self) -> Result<Literal> {
        if self.accept_symbol("-") {
            return self.negative_literal().ok_or(Error::Syntax);
        }
        match self.next()? {
            Token::Literal(literal) => Ok(literal),
            Token::Word(word) if word == "true" => Ok(Literal::Bool(true)),
            Token::Word(word) if word == "false" => Ok(Literal::Bool(false)),
            _ => Err(Error::Syntax),
        }
    }

    /// The negated number that follows a `-`, if one does.
    fn negative_literal(&mut self) -> Option<Literal> {
        let literal = match self.peek() {
            Some(Token::Literal(Literal::Int(value))) => Literal::Int(-value),
            Some(Token::Literal(Literal::Dec(value))) => Literal::Dec(-value),
            _ => return None,
        };
        self.pos += 1;
        Some(literal)
    }

    fn sum(&mut self) -> Result<Expr> {
        let mut left = self.product()?;
        loop {
            let op = match self.peek() {
                Some(Token::Symbol("+")) => ArithOp::Add,
                Some(Token::Symbol("-")) => ArithOp::Sub,
                _ => return Ok(left),
            };
            self.pos += 1;
            left = Expr::Arith(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Token::Symbol("*")) => ArithOp::Mul,
                Some(Token::Symbol("/")) => ArithOp::Div,
                Some(Token::Symbol("%")) => ArithOp::Rem,
                _ => return Ok(left),
            };
            self.pos += 1;
            left = Expr::Arith(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.accept_symbol("-") {
            return Ok(match self.negative_literal() {
                Some(literal) => Expr::Literal(literal),
                None => Expr::Neg(Box::new(self.unary()?)),
            });
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr> {
        if self.accept_symbol("(") {
            let inner = self.expr()?;
            self.expect_symbol(")")?;
            return Ok(inner);
        }
        if self.accept_word("null") {
            return Ok(Expr::Null);
        }
        if !self.at_name() {
            return Ok(Expr::Literal(self.literal()?));
        }
        let name = self.name()?;
        if !self.accept_symbol("(") {
            return Ok(Expr::Name(name));
        }
        let arguments = if self.peek() == Some(&Token::Symbol(")")) {
            Vec::new()
        } else {
            self.list(Self::expr)?
        };
        self.expect_symbol(")")?;
        Ok(Expr::Call(name, arguments))
    }
}
