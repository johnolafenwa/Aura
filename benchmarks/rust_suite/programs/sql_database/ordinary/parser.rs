//! A recursive descent parser.

use crate::ast::*;
use crate::error::{Error, Result};
use crate::lexer::{tokenize, Keyword, Symbol, Token, TokenKind};
use crate::value::{Arithmetic, Type, Value};

pub fn parse(source: &str) -> Result<Statement> {
    let mut parser = Parser {
        source,
        tokens: tokenize(source)?,
        position: 0,
    };
    let statement = parser.statement()?;
    parser.accept_symbol(Symbol::Semicolon);
    match parser.peek() {
        TokenKind::End => Ok(statement),
        _ => Err(Error::Syntax),
    }
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    position: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.position].kind
    }

    fn peek_ahead(&self, distance: usize) -> &TokenKind {
        let last = self.tokens.len() - 1;
        &self.tokens[(self.position + distance).min(last)].kind
    }

    /// Takes the current token, leaving nothing useful in its place.
    fn take(&mut self) -> TokenKind {
        if self.position + 1 == self.tokens.len() {
            return TokenKind::End;
        }
        let kind = std::mem::replace(&mut self.tokens[self.position].kind, TokenKind::End);
        self.position += 1;
        kind
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        *self.peek() == TokenKind::Keyword(keyword)
    }

    fn at_symbol(&self, symbol: Symbol) -> bool {
        *self.peek() == TokenKind::Symbol(symbol)
    }

    fn accept_keyword(&mut self, keyword: Keyword) -> bool {
        // Not `position += found as usize`: rustc 1.95.0 miscompiles a
        // comparison that is both cast and branched on.
        if self.at_keyword(keyword) {
            self.position += 1;
            return true;
        }
        false
    }

    fn accept_symbol(&mut self, symbol: Symbol) -> bool {
        if self.at_symbol(symbol) {
            self.position += 1;
            return true;
        }
        false
    }

    fn expect_keyword(&mut self, keyword: Keyword) -> Result<()> {
        self.accept_keyword(keyword)
            .then_some(())
            .ok_or(Error::Syntax)
    }

    fn expect_symbol(&mut self, symbol: Symbol) -> Result<()> {
        self.accept_symbol(symbol)
            .then_some(())
            .ok_or(Error::Syntax)
    }

    fn name(&mut self) -> Result<String> {
        match self.take() {
            TokenKind::Name(name) => Ok(name),
            _ => Err(Error::Syntax),
        }
    }

    fn comma_separated<T>(
        &mut self,
        mut part: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut parts = vec![part(self)?];
        while self.accept_symbol(Symbol::Comma) {
            parts.push(part(self)?);
        }
        Ok(parts)
    }

    fn parenthesized<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.expect_symbol(Symbol::LeftParen)?;
        let value = inner(self)?;
        self.expect_symbol(Symbol::RightParen)?;
        Ok(value)
    }

    fn name_list(&mut self) -> Result<Vec<String>> {
        self.parenthesized(|p| p.comma_separated(Self::name))
    }

    // Statements.

    fn statement(&mut self) -> Result<Statement> {
        if self.at_keyword(Keyword::Select) {
            return Ok(Statement::Query(self.query()?));
        }
        let TokenKind::Keyword(keyword) = self.take() else {
            return Err(Error::Syntax);
        };
        match keyword {
            Keyword::Create => self.create(),
            Keyword::Drop => self.drop(),
            Keyword::Insert => self.insert(),
            Keyword::Update => self.update(),
            Keyword::Delete => {
                self.expect_keyword(Keyword::From)?;
                Ok(Statement::Delete {
                    table: self.name()?,
                    filter: self.filter()?,
                })
            }
            Keyword::Explain => Ok(Statement::Explain(self.query()?)),
            Keyword::Begin => Ok(Statement::Begin),
            Keyword::Commit => Ok(Statement::Commit),
            Keyword::Rollback => Ok(Statement::Rollback),
            Keyword::Checkpoint => Ok(Statement::Checkpoint),
            _ => Err(Error::Syntax),
        }
    }

    /// The statement's text without the semicolon.
    fn definition(&self) -> String {
        let end = self.tokens[self.position].start;
        self.source[self.tokens[0].start..end]
            .trim_end()
            .to_string()
    }

    fn create(&mut self) -> Result<Statement> {
        if self.accept_keyword(Keyword::Table) {
            let name = self.name()?;
            let columns = self.parenthesized(|p| p.comma_separated(Self::column))?;
            if columns.iter().filter(|c| c.primary_key).count() > 1 {
                return Err(Error::Syntax);
            }
            return Ok(Statement::CreateTable {
                name,
                columns,
                definition: self.definition(),
            });
        }
        let unique = self.accept_keyword(Keyword::Unique);
        self.expect_keyword(Keyword::Index)?;
        let name = self.name()?;
        self.expect_keyword(Keyword::On)?;
        let index = CreateIndex {
            name,
            table: self.name()?,
            columns: self.name_list()?,
            unique,
        };
        Ok(Statement::CreateIndex {
            index,
            definition: self.definition(),
        })
    }

    fn column(&mut self) -> Result<ColumnDef> {
        let mut column = ColumnDef {
            name: self.name()?,
            ty: self.column_type()?,
            primary_key: false,
            not_null: false,
            unique: false,
            default: None,
            check: None,
        };
        // Each option may appear once.
        let set = |flag: &mut bool| {
            if std::mem::replace(flag, true) {
                Err(Error::Syntax)
            } else {
                Ok(())
            }
        };
        loop {
            if self.accept_keyword(Keyword::Primary) {
                self.expect_keyword(Keyword::Key)?;
                set(&mut column.primary_key)?;
            } else if self.accept_keyword(Keyword::Not) {
                self.expect_keyword(Keyword::Null)?;
                set(&mut column.not_null)?;
            } else if self.accept_keyword(Keyword::Unique) {
                set(&mut column.unique)?;
            } else if self.accept_keyword(Keyword::Default) {
                if column.default.replace(self.default_literal()?).is_some() {
                    return Err(Error::Syntax);
                }
            } else if self.accept_keyword(Keyword::Check) {
                if column
                    .check
                    .replace(self.parenthesized(Self::expr)?)
                    .is_some()
                {
                    return Err(Error::Syntax);
                }
            } else {
                return Ok(column);
            }
        }
    }

    fn column_type(&mut self) -> Result<Type> {
        match self.name()?.as_str() {
            "integer" => Ok(Type::Integer),
            "decimal" => Ok(Type::Decimal),
            "text" => Ok(Type::Text),
            _ => Err(Error::Syntax),
        }
    }

    fn default_literal(&mut self) -> Result<Value> {
        let negative = self.accept_symbol(Symbol::Minus);
        match (self.take(), negative) {
            (TokenKind::Integer(n), false) => Ok(Value::Integer(n)),
            (TokenKind::Integer(n), true) => Ok(Value::Integer(-n)),
            (TokenKind::Decimal(n), false) => Ok(Value::Decimal(n)),
            (TokenKind::Decimal(n), true) => Ok(Value::Decimal(-n)),
            (TokenKind::Text(s), false) => Ok(Value::Text(s.into())),
            (TokenKind::Keyword(Keyword::Null), false) => Ok(Value::Null),
            _ => Err(Error::Syntax),
        }
    }

    fn drop(&mut self) -> Result<Statement> {
        if self.accept_keyword(Keyword::Table) {
            return Ok(Statement::DropTable(self.name()?));
        }
        self.expect_keyword(Keyword::Index)?;
        Ok(Statement::DropIndex(self.name()?))
    }

    fn insert(&mut self) -> Result<Statement> {
        self.expect_keyword(Keyword::Into)?;
        let table = self.name()?;
        let columns = if self.at_symbol(Symbol::LeftParen) {
            Some(self.name_list()?)
        } else {
            None
        };
        let source = if self.accept_keyword(Keyword::Values) {
            InsertSource::Values(self.comma_separated(|p| p.parenthesized(Self::expr_list))?)
        } else {
            InsertSource::Query(self.query()?)
        };
        Ok(Statement::Insert {
            table,
            columns,
            source,
        })
    }

    fn update(&mut self) -> Result<Statement> {
        let table = self.name()?;
        self.expect_keyword(Keyword::Set)?;
        let assignments = self.comma_separated(|p| {
            let column = p.name()?;
            p.expect_symbol(Symbol::Equal)?;
            Ok((column, p.expr()?))
        })?;
        Ok(Statement::Update {
            table,
            assignments,
            filter: self.filter()?,
        })
    }

    fn filter(&mut self) -> Result<Option<Expr>> {
        self.optional_expr(Keyword::Where)
    }

    fn optional_expr(&mut self, keyword: Keyword) -> Result<Option<Expr>> {
        if self.accept_keyword(keyword) {
            self.expr().map(Some)
        } else {
            Ok(None)
        }
    }

    // Queries.

    fn query(&mut self) -> Result<Query> {
        let first = self.select()?;
        let mut rest = Vec::new();
        while self.accept_keyword(Keyword::Union) {
            let all = matches!(self.peek(), TokenKind::Name(name) if name == "all");
            if all {
                self.position += 1;
            }
            rest.push(Union {
                all,
                select: self.select()?,
            });
        }
        let mut order_by = Vec::new();
        if self.accept_keyword(Keyword::Order) {
            self.expect_keyword(Keyword::By)?;
            order_by = self.comma_separated(|p| {
                let expr = p.expr()?;
                let descending = p.accept_keyword(Keyword::Desc);
                if !descending {
                    p.accept_keyword(Keyword::Asc);
                }
                Ok(OrderTerm { expr, descending })
            })?;
        }
        let limit = self.optional_expr(Keyword::Limit)?;
        let offset = if limit.is_some() {
            self.optional_expr(Keyword::Offset)?
        } else {
            None
        };
        Ok(Query {
            first,
            rest,
            order_by,
            limit,
            offset,
        })
    }

    fn select(&mut self) -> Result<Select> {
        self.expect_keyword(Keyword::Select)?;
        let distinct = self.accept_keyword(Keyword::Distinct);
        let items = self.comma_separated(Self::item)?;
        let sources = if self.accept_keyword(Keyword::From) {
            self.sources()?
        } else {
            Vec::new()
        };
        let filter = self.filter()?;
        let mut group_by = Vec::new();
        if self.accept_keyword(Keyword::Group) {
            self.expect_keyword(Keyword::By)?;
            group_by = self.expr_list()?;
        }
        let having = self.optional_expr(Keyword::Having)?;
        Ok(Select {
            distinct,
            items,
            sources,
            filter,
            group_by,
            having,
        })
    }

    fn item(&mut self) -> Result<Item> {
        if self.accept_symbol(Symbol::Star) {
            return Ok(Item::All);
        }
        if matches!(self.peek(), TokenKind::Name(_))
            && *self.peek_ahead(1) == TokenKind::Symbol(Symbol::Dot)
            && *self.peek_ahead(2) == TokenKind::Symbol(Symbol::Star)
        {
            let source = self.name()?;
            self.position += 2;
            return Ok(Item::AllOf(source));
        }
        Ok(Item::Expr {
            expr: self.expr()?,
            alias: self.alias()?,
        })
    }

    fn alias(&mut self) -> Result<Option<String>> {
        if self.accept_keyword(Keyword::As) || matches!(self.peek(), TokenKind::Name(_)) {
            return self.name().map(Some);
        }
        Ok(None)
    }

    fn sources(&mut self) -> Result<Vec<Source>> {
        let mut sources = vec![self.source()?];
        loop {
            let left = self.accept_keyword(Keyword::Left);
            if left {
                self.expect_keyword(Keyword::Join)?;
            } else if !self.accept_keyword(Keyword::Join) {
                return Ok(sources);
            }
            let mut source = self.source()?;
            self.expect_keyword(Keyword::On)?;
            source.join = Some(Join {
                left,
                on: self.expr()?,
            });
            sources.push(source);
        }
    }

    fn source(&mut self) -> Result<Source> {
        if self.at_symbol(Symbol::LeftParen) {
            let query = self.parenthesized(Self::query)?;
            let name = self.alias()?.ok_or(Error::Syntax)?;
            return Ok(Source {
                kind: SourceKind::Derived(query),
                name,
                join: None,
            });
        }
        let table = self.name()?;
        let name = self.alias()?.unwrap_or_else(|| table.clone());
        Ok(Source {
            kind: SourceKind::Table(table),
            name,
            join: None,
        })
    }

    // Expressions, loosest first.

    fn expr_list(&mut self) -> Result<Vec<Expr>> {
        self.comma_separated(Self::expr)
    }

    fn expr(&mut self) -> Result<Expr> {
        let mut left = self.conjunction()?;
        while self.accept_keyword(Keyword::Or) {
            left = Expr::Or(Box::new(left), Box::new(self.conjunction()?));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Expr> {
        let mut left = self.negation()?;
        while self.accept_keyword(Keyword::And) {
            left = Expr::And(Box::new(left), Box::new(self.negation()?));
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Expr> {
        if self.accept_keyword(Keyword::Not) {
            return Ok(Expr::Not(Box::new(self.negation()?)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr> {
        let mut left = self.sum()?;
        loop {
            let comparison = match self.peek() {
                TokenKind::Symbol(Symbol::Equal) => Comparison::Equal,
                TokenKind::Symbol(Symbol::NotEqual) => Comparison::NotEqual,
                TokenKind::Symbol(Symbol::Less) => Comparison::Less,
                TokenKind::Symbol(Symbol::LessEqual) => Comparison::LessEqual,
                TokenKind::Symbol(Symbol::Greater) => Comparison::Greater,
                TokenKind::Symbol(Symbol::GreaterEqual) => Comparison::GreaterEqual,
                TokenKind::Keyword(Keyword::Is) => {
                    self.position += 1;
                    let negated = self.accept_keyword(Keyword::Not);
                    self.expect_keyword(Keyword::Null)?;
                    left = negate_if(negated, Expr::IsNull(Box::new(left)));
                    continue;
                }
                TokenKind::Keyword(
                    Keyword::Not | Keyword::Between | Keyword::In | Keyword::Like,
                ) => {
                    left = self.predicate(left)?;
                    continue;
                }
                _ => return Ok(left),
            };
            self.position += 1;
            left = Expr::Compare(comparison, Box::new(left), Box::new(self.sum()?));
        }
    }

    /// `[NOT] BETWEEN`, `[NOT] IN` and `[NOT] LIKE`.
    fn predicate(&mut self, value: Expr) -> Result<Expr> {
        let value = Box::new(value);
        let negated = self.accept_keyword(Keyword::Not);
        let predicate = if self.accept_keyword(Keyword::Between) {
            let low = Box::new(self.sum()?);
            self.expect_keyword(Keyword::And)?;
            Expr::Between {
                value,
                low,
                high: Box::new(self.sum()?),
            }
        } else if self.accept_keyword(Keyword::Like) {
            Expr::Like(value, Box::new(self.sum()?))
        } else {
            self.expect_keyword(Keyword::In)?;
            self.parenthesized(|p| {
                Ok(if p.at_keyword(Keyword::Select) {
                    Expr::InQuery(value, Box::new(p.query()?))
                } else {
                    Expr::InList(value, p.expr_list()?)
                })
            })?
        };
        Ok(negate_if(negated, predicate))
    }

    fn sum(&mut self) -> Result<Expr> {
        let mut left = self.product()?;
        loop {
            let op = match self.peek() {
                TokenKind::Symbol(Symbol::Plus) => Arithmetic::Add,
                TokenKind::Symbol(Symbol::Minus) => Arithmetic::Subtract,
                _ => return Ok(left),
            };
            self.position += 1;
            left = Expr::Arithmetic(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr> {
        let mut left = self.concatenation()?;
        loop {
            let op = match self.peek() {
                TokenKind::Symbol(Symbol::Star) => Arithmetic::Multiply,
                TokenKind::Symbol(Symbol::Slash) => Arithmetic::Divide,
                TokenKind::Symbol(Symbol::Percent) => Arithmetic::Remainder,
                _ => return Ok(left),
            };
            self.position += 1;
            left = Expr::Arithmetic(op, Box::new(left), Box::new(self.concatenation()?));
        }
    }

    fn concatenation(&mut self) -> Result<Expr> {
        let mut left = self.unary()?;
        while self.accept_symbol(Symbol::Concat) {
            left = Expr::Concat(Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.accept_symbol(Symbol::Minus) {
            return Ok(Expr::Negate(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr> {
        if self.at_symbol(Symbol::LeftParen) {
            return self.parenthesized(|p| {
                if p.at_keyword(Keyword::Select) {
                    Ok(Expr::Scalar(Box::new(p.query()?)))
                } else {
                    p.expr()
                }
            });
        }
        match self.take() {
            TokenKind::Integer(n) => Ok(Expr::Literal(Value::Integer(n))),
            TokenKind::Decimal(n) => Ok(Expr::Literal(Value::Decimal(n))),
            TokenKind::Text(s) => Ok(Expr::Literal(Value::Text(s.into()))),
            TokenKind::Keyword(Keyword::Null) => Ok(Expr::Literal(Value::Null)),
            TokenKind::Keyword(Keyword::Exists) => self.exists(),
            TokenKind::Keyword(Keyword::Not) => {
                self.expect_keyword(Keyword::Exists)?;
                Ok(Expr::Not(Box::new(self.exists()?)))
            }
            TokenKind::Keyword(Keyword::Case) => self.case(),
            TokenKind::Keyword(Keyword::Cast) => self.parenthesized(|p| {
                let value = p.expr()?;
                p.expect_keyword(Keyword::As)?;
                Ok(Expr::Cast(Box::new(value), p.column_type()?))
            }),
            TokenKind::Name(name) => {
                if self.at_symbol(Symbol::LeftParen) {
                    self.call(name)
                } else if self.accept_symbol(Symbol::Dot) {
                    Ok(Expr::Column {
                        source: Some(name),
                        name: self.name()?,
                    })
                } else {
                    Ok(Expr::Column { source: None, name })
                }
            }
            _ => Err(Error::Syntax),
        }
    }

    fn exists(&mut self) -> Result<Expr> {
        Ok(Expr::Exists(Box::new(self.parenthesized(Self::query)?)))
    }

    fn call(&mut self, name: String) -> Result<Expr> {
        self.parenthesized(|p| {
            if name == "count" {
                if p.accept_symbol(Symbol::Star) {
                    return Ok(Expr::CountRows);
                }
                if p.accept_keyword(Keyword::Distinct) {
                    return Ok(Expr::CountDistinct(Box::new(p.expr()?)));
                }
            }
            let arguments = if p.at_symbol(Symbol::RightParen) {
                Vec::new()
            } else {
                p.expr_list()?
            };
            Ok(Expr::Call { name, arguments })
        })
    }

    fn case(&mut self) -> Result<Expr> {
        let operand = if self.at_keyword(Keyword::When) {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        let mut arms = Vec::new();
        while self.accept_keyword(Keyword::When) {
            let when = self.expr()?;
            self.expect_keyword(Keyword::Then)?;
            arms.push((when, self.expr()?));
        }
        if arms.is_empty() {
            return Err(Error::Syntax);
        }
        let otherwise = self.optional_expr(Keyword::Else)?.map(Box::new);
        self.expect_keyword(Keyword::End)?;
        Ok(Expr::Case {
            operand,
            arms,
            otherwise,
        })
    }
}

fn negate_if(negated: bool, expr: Expr) -> Expr {
    if negated {
        Expr::Not(Box::new(expr))
    } else {
        expr
    }
}
