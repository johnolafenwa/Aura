//! A recursive descent parser over borrowed tokens.

use std::cell::Cell;

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;

use crate::ast::*;
use crate::error::{Error, Result};
use crate::lexer::{tokenize, Kind, Token};
use crate::value::{Arithmetic, Type, Value};

pub fn parse<'a>(source: &'a [u8], arena: &'a Bump) -> Result<Statement<'a>> {
    let mut parser = Parser {
        source,
        arena,
        tokens: tokenize(source, arena)?,
        position: 0,
    };
    let statement = parser.statement()?;
    parser.accept(Kind::Semicolon);
    if parser.at(Kind::End) {
        Ok(statement)
    } else {
        Err(Error::Syntax)
    }
}

/// How tightly operators bind. 0 is for tokens that are not operators.
mod level {
    use crate::lexer::Kind;

    pub const OR: u8 = 1;
    const AND: u8 = 2;
    pub const NOT: u8 = 3;
    pub const COMPARISON: u8 = 4;
    pub const SUM: u8 = 5;
    const PRODUCT: u8 = 6;
    const CONCAT: u8 = 7;

    static LEVELS: [u8; Kind::COUNT] = {
        let mut levels = [0; Kind::COUNT];
        levels[Kind::Or as usize] = OR;
        levels[Kind::And as usize] = AND;
        let comparisons = [
            Kind::Equal,
            Kind::NotEqual,
            Kind::Less,
            Kind::LessEqual,
            Kind::Greater,
            Kind::GreaterEqual,
            Kind::Is,
            Kind::Not,
            Kind::Between,
            Kind::In,
            Kind::Like,
        ];
        let mut i = 0;
        while i < comparisons.len() {
            levels[comparisons[i] as usize] = COMPARISON;
            i += 1;
        }
        levels[Kind::Plus as usize] = SUM;
        levels[Kind::Minus as usize] = SUM;
        levels[Kind::Star as usize] = PRODUCT;
        levels[Kind::Slash as usize] = PRODUCT;
        levels[Kind::Percent as usize] = PRODUCT;
        levels[Kind::Concat as usize] = CONCAT;
        levels
    };

    #[inline]
    pub fn of(kind: Kind) -> u8 {
        LEVELS[kind as usize]
    }
}

struct Parser<'a> {
    source: &'a [u8],
    arena: &'a Bump,
    /// The last one is `End`, which `position` never passes.
    tokens: &'a [Token<'a>],
    position: usize,
}

impl<'a> Parser<'a> {
    #[inline]
    fn peek(&self) -> Kind {
        self.tokens[self.position].kind
    }

    fn peek_ahead(&self, distance: usize) -> Kind {
        self.tokens
            .get(self.position + distance)
            .map_or(Kind::End, |t| t.kind)
    }

    #[inline]
    fn take(&mut self) -> &'a Token<'a> {
        let token = &self.tokens[self.position];
        if token.kind != Kind::End {
            self.position += 1;
        }
        token
    }

    #[inline]
    fn at(&self, kind: Kind) -> bool {
        self.peek() == kind
    }

    #[inline]
    fn accept(&mut self, kind: Kind) -> bool {
        // Not `position += found as usize`: rustc 1.95.0 miscompiles a
        // comparison that is both cast and branched on.
        if self.at(kind) {
            self.position += 1;
            return true;
        }
        false
    }

    #[inline]
    fn expect(&mut self, kind: Kind) -> Result<()> {
        if self.accept(kind) {
            Ok(())
        } else {
            Err(Error::Syntax)
        }
    }

    fn name(&mut self) -> Result<Name<'a>> {
        let token = self.take();
        if token.kind == Kind::Name {
            Ok(token.text)
        } else {
            Err(Error::Syntax)
        }
    }

    fn alloc(&self, expr: Expr<'a>) -> Boxed<'a> {
        self.arena.alloc(expr)
    }

    fn comma_separated<T>(
        &mut self,
        mut part: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<&'a mut [T]> {
        let mut parts = BumpVec::with_capacity_in(4, self.arena);
        parts.push(part(self)?);
        while self.accept(Kind::Comma) {
            parts.push(part(self)?);
        }
        Ok(parts.into_bump_slice_mut())
    }

    fn parenthesized<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.expect(Kind::LeftParen)?;
        let value = inner(self)?;
        self.expect(Kind::RightParen)?;
        Ok(value)
    }

    fn name_list(&mut self) -> Result<&'a [Name<'a>]> {
        self.parenthesized(|p| Ok(&*p.comma_separated(Self::name)?))
    }

    // Statements.

    fn statement(&mut self) -> Result<Statement<'a>> {
        if self.at(Kind::Select) {
            return Ok(Statement::Query(self.query()?));
        }
        match self.take().kind {
            Kind::Create => self.create(),
            Kind::Drop => {
                if self.accept(Kind::Table) {
                    return Ok(Statement::DropTable(self.name()?));
                }
                self.expect(Kind::Index)?;
                Ok(Statement::DropIndex(self.name()?))
            }
            Kind::Insert => self.insert(),
            Kind::Update => self.update(),
            Kind::Delete => {
                self.expect(Kind::From)?;
                Ok(Statement::Delete {
                    table: self.name()?,
                    filter: self.optional(Kind::Where)?,
                })
            }
            Kind::Explain => Ok(Statement::Explain(self.query()?)),
            Kind::Begin => Ok(Statement::Begin),
            Kind::Commit => Ok(Statement::Commit),
            Kind::Rollback => Ok(Statement::Rollback),
            Kind::Checkpoint => Ok(Statement::Checkpoint),
            _ => Err(Error::Syntax),
        }
    }

    /// The statement's text without the semicolon.
    fn definition(&self) -> &'a [u8] {
        let end = self.tokens[self.position].start as usize;
        self.source[self.tokens[0].start as usize..end].trim_ascii_end()
    }

    fn create(&mut self) -> Result<Statement<'a>> {
        if self.accept(Kind::Table) {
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
        let unique = self.accept(Kind::Unique);
        self.expect(Kind::Index)?;
        let name = self.name()?;
        self.expect(Kind::On)?;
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

    fn column(&mut self) -> Result<ColumnDef<'a>> {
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
            if self.accept(Kind::Primary) {
                self.expect(Kind::Key)?;
                set(&mut column.primary_key)?;
            } else if self.accept(Kind::Not) {
                self.expect(Kind::Null)?;
                set(&mut column.not_null)?;
            } else if self.accept(Kind::Unique) {
                set(&mut column.unique)?;
            } else if self.accept(Kind::Default) {
                if column.default.replace(self.default_literal()?).is_some() {
                    return Err(Error::Syntax);
                }
            } else if self.accept(Kind::Check) {
                let check = self.parenthesized(Self::expr)?;
                if column.check.replace(check).is_some() {
                    return Err(Error::Syntax);
                }
            } else {
                return Ok(column);
            }
        }
    }

    fn column_type(&mut self) -> Result<Type> {
        match self.name()? {
            b"integer" => Ok(Type::Integer),
            b"decimal" => Ok(Type::Decimal),
            b"text" => Ok(Type::Text),
            _ => Err(Error::Syntax),
        }
    }

    fn default_literal(&mut self) -> Result<Value<'a>> {
        let negative = self.accept(Kind::Minus);
        let token = self.take();
        let number = if negative {
            -token.number
        } else {
            token.number
        };
        match token.kind {
            Kind::Integer => Ok(Value::Integer(number)),
            Kind::Decimal => Ok(Value::Decimal(number)),
            Kind::Text if !negative => Ok(Value::Text(token.text)),
            Kind::Null if !negative => Ok(Value::Null),
            _ => Err(Error::Syntax),
        }
    }

    fn insert(&mut self) -> Result<Statement<'a>> {
        self.expect(Kind::Into)?;
        let table = self.name()?;
        let columns = if self.at(Kind::LeftParen) {
            Some(self.name_list()?)
        } else {
            None
        };
        let source = if self.accept(Kind::Values) {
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

    fn update(&mut self) -> Result<Statement<'a>> {
        let table = self.name()?;
        self.expect(Kind::Set)?;
        let assignments = self.comma_separated(|p| {
            let column = p.name()?;
            p.expect(Kind::Equal)?;
            Ok((column, p.expr()?))
        })?;
        Ok(Statement::Update {
            table,
            assignments,
            filter: self.optional(Kind::Where)?,
        })
    }

    fn optional(&mut self, keyword: Kind) -> Result<Option<Boxed<'a>>> {
        if self.accept(keyword) {
            self.expr().map(Some)
        } else {
            Ok(None)
        }
    }

    // Queries.

    fn query(&mut self) -> Result<&'a mut Query<'a>> {
        let mut selects = BumpVec::with_capacity_in(1, self.arena);
        selects.push(self.select(false)?);
        while self.accept(Kind::Union) {
            let all = self.at(Kind::Name) && self.tokens[self.position].text == b"all";
            if all {
                self.position += 1;
            }
            selects.push(self.select(all)?);
        }
        let mut order_by: &mut [OrderTerm] = &mut [];
        if self.accept(Kind::Order) {
            self.expect(Kind::By)?;
            order_by = self.comma_separated(|p| {
                let expr = p.expr()?;
                let descending = p.accept(Kind::Desc);
                if !descending {
                    p.accept(Kind::Asc);
                }
                Ok(OrderTerm { expr, descending })
            })?;
        }
        let limit = self.optional(Kind::Limit)?;
        let offset = if limit.is_some() {
            self.optional(Kind::Offset)?
        } else {
            None
        };
        let selects = selects.into_bump_slice_mut();
        Ok(self.arena.alloc(Query {
            selects,
            order_by,
            limit,
            offset,
        }))
    }

    fn select(&mut self, union_all: bool) -> Result<Select<'a>> {
        self.expect(Kind::Select)?;
        let distinct = self.accept(Kind::Distinct);
        let items = self.comma_separated(Self::item)?;
        let sources = if self.accept(Kind::From) {
            self.sources()?
        } else {
            &mut []
        };
        let filter = self.optional(Kind::Where)?;
        let mut group_by: &mut [Boxed] = &mut [];
        if self.accept(Kind::Group) {
            self.expect(Kind::By)?;
            group_by = self.expr_list()?;
        }
        let having = self.optional(Kind::Having)?;
        Ok(Select {
            union_all,
            distinct,
            items,
            sources,
            filter,
            group_by,
            having,
        })
    }

    fn item(&mut self) -> Result<Item<'a>> {
        if self.accept(Kind::Star) {
            return Ok(Item::All);
        }
        if self.at(Kind::Name)
            && self.peek_ahead(1) == Kind::Dot
            && self.peek_ahead(2) == Kind::Star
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

    fn alias(&mut self) -> Result<Option<Name<'a>>> {
        if self.accept(Kind::As) || self.at(Kind::Name) {
            return self.name().map(Some);
        }
        Ok(None)
    }

    fn sources(&mut self) -> Result<&'a mut [Source<'a>]> {
        let mut sources = BumpVec::with_capacity_in(2, self.arena);
        sources.push(self.source()?);
        loop {
            let left = self.accept(Kind::Left);
            if left {
                self.expect(Kind::Join)?;
            } else if !self.accept(Kind::Join) {
                return Ok(sources.into_bump_slice_mut());
            }
            let mut source = self.source()?;
            self.expect(Kind::On)?;
            source.left = left;
            source.on = Some(self.expr()?);
            sources.push(source);
        }
    }

    fn source(&mut self) -> Result<Source<'a>> {
        if self.at(Kind::LeftParen) {
            let query = self.parenthesized(Self::query)?;
            let name = self.alias()?.ok_or(Error::Syntax)?;
            return Ok(Source {
                kind: SourceKind::Derived(query),
                name,
                left: false,
                on: None,
            });
        }
        let table = self.name()?;
        let name = self.alias()?.unwrap_or(table);
        Ok(Source {
            kind: SourceKind::Table(table),
            name,
            left: false,
            on: None,
        })
    }

    // Expressions.

    fn expr_list(&mut self) -> Result<&'a mut [Boxed<'a>]> {
        self.comma_separated(Self::expr)
    }

    fn expr(&mut self) -> Result<Boxed<'a>> {
        self.binary(level::OR)
    }

    /// Parses operators that bind at least as tightly as `floor`. All of them
    /// associate to the left.
    fn binary(&mut self, floor: u8) -> Result<Boxed<'a>> {
        // What is to the left cannot be an operand of a tighter operator.
        let mut ceiling = u8::MAX;
        let mut left = if floor <= level::NOT && self.accept(Kind::Not) {
            ceiling = level::NOT;
            let inner = self.binary(level::NOT)?;
            self.alloc(Expr::Not(inner))
        } else {
            self.unary()?
        };
        loop {
            let operator = self.peek();
            let level = level::of(operator);
            if level < floor || level > ceiling || level == 0 {
                return Ok(left);
            }
            ceiling = level;
            if level == level::COMPARISON && operator > Kind::GreaterEqual {
                left = self.predicate(left)?;
                continue;
            }
            self.position += 1;
            let right = self.binary(level + 1)?;
            let (a, b) = (left, right);
            left = self.alloc(match operator {
                Kind::Equal => Expr::Compare(Comparison::Equal, a, b),
                Kind::NotEqual => Expr::Compare(Comparison::NotEqual, a, b),
                Kind::Less => Expr::Compare(Comparison::Less, a, b),
                Kind::LessEqual => Expr::Compare(Comparison::LessEqual, a, b),
                Kind::Greater => Expr::Compare(Comparison::Greater, a, b),
                Kind::GreaterEqual => Expr::Compare(Comparison::GreaterEqual, a, b),
                Kind::And => Expr::And(a, b),
                Kind::Or => Expr::Or(a, b),
                Kind::Plus => Expr::Arithmetic(Arithmetic::Add, a, b),
                Kind::Minus => Expr::Arithmetic(Arithmetic::Subtract, a, b),
                Kind::Star => Expr::Arithmetic(Arithmetic::Multiply, a, b),
                Kind::Slash => Expr::Arithmetic(Arithmetic::Divide, a, b),
                Kind::Percent => Expr::Arithmetic(Arithmetic::Remainder, a, b),
                _ => Expr::Concat(a, b),
            });
        }
    }

    fn negate_if(&self, negated: bool, expr: Expr<'a>) -> Boxed<'a> {
        let expr = self.alloc(expr);
        if negated {
            self.alloc(Expr::Not(expr))
        } else {
            expr
        }
    }

    /// `IS [NOT] NULL`, `[NOT] BETWEEN`, `[NOT] IN` and `[NOT] LIKE`.
    fn predicate(&mut self, value: Boxed<'a>) -> Result<Boxed<'a>> {
        if self.accept(Kind::Is) {
            let negated = self.accept(Kind::Not);
            self.expect(Kind::Null)?;
            return Ok(self.negate_if(negated, Expr::IsNull(value)));
        }
        let negated = self.accept(Kind::Not);
        let predicate = if self.accept(Kind::Between) {
            let low = self.binary(level::SUM)?;
            self.expect(Kind::And)?;
            let high = self.binary(level::SUM)?;
            Expr::Between(self.arena.alloc([value, low, high]))
        } else if self.accept(Kind::Like) {
            Expr::Like(value, self.binary(level::SUM)?)
        } else {
            self.expect(Kind::In)?;
            self.parenthesized(|p| {
                Ok(if p.at(Kind::Select) {
                    let query = p.query()?;
                    Expr::InQuery(value, p.subquery(SubqueryUse::In, query))
                } else {
                    Expr::InList(value, p.expr_list()?)
                })
            })?
        };
        Ok(self.negate_if(negated, predicate))
    }

    fn unary(&mut self) -> Result<Boxed<'a>> {
        if self.accept(Kind::Minus) {
            let inner = self.unary()?;
            return Ok(self.alloc(Expr::Negate(inner)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Boxed<'a>> {
        let token = self.take();
        let expr = match token.kind {
            Kind::Integer => Expr::Literal(Value::Integer(token.number)),
            Kind::Decimal => Expr::Literal(Value::Decimal(token.number)),
            Kind::Text => Expr::Literal(Value::Text(token.text)),
            Kind::Null => Expr::Literal(Value::Null),
            Kind::Name => {
                if self.accept(Kind::Dot) {
                    Expr::UnresolvedColumn {
                        source: Some(token.text),
                        name: self.name()?,
                    }
                } else if self.at(Kind::LeftParen) {
                    self.parenthesized(|p| p.call(token.text))?
                } else {
                    Expr::UnresolvedColumn {
                        source: None,
                        name: token.text,
                    }
                }
            }
            Kind::LeftParen => {
                let inner = if self.at(Kind::Select) {
                    let query = self.query()?;
                    self.alloc(Expr::Subquery(self.subquery(SubqueryUse::Scalar, query)))
                } else {
                    self.expr()?
                };
                self.expect(Kind::RightParen)?;
                return Ok(inner);
            }
            Kind::Exists => self.exists()?,
            Kind::Not => {
                self.expect(Kind::Exists)?;
                let exists = self.exists()?;
                Expr::Not(self.alloc(exists))
            }
            Kind::Case => self.case()?,
            Kind::Cast => self.parenthesized(|p| {
                let value = p.expr()?;
                p.expect(Kind::As)?;
                Ok(Expr::Cast(value, p.column_type()?))
            })?,
            _ => return Err(Error::Syntax),
        };
        Ok(self.alloc(expr))
    }

    fn subquery(&self, usage: SubqueryUse, query: &'a mut Query<'a>) -> &'a Subquery<'a> {
        self.arena.alloc(Subquery {
            usage,
            query: Cell::new(Some(query)),
            plan: Cell::new(None),
            result: Cell::new(None),
        })
    }

    fn exists(&mut self) -> Result<Expr<'a>> {
        let query = self.parenthesized(Self::query)?;
        Ok(Expr::Subquery(self.subquery(SubqueryUse::Exists, query)))
    }

    /// What is between the parentheses of a call.
    fn call(&mut self, name: Name<'a>) -> Result<Expr<'a>> {
        if name == b"count" {
            if self.accept(Kind::Star) {
                return Ok(Expr::UnresolvedAggregate(
                    AggregateFunction::CountRows,
                    None,
                ));
            }
            if self.accept(Kind::Distinct) {
                let argument = Some(self.expr()?);
                return Ok(Expr::UnresolvedAggregate(
                    AggregateFunction::CountDistinct,
                    argument,
                ));
            }
        }
        let arguments = if self.at(Kind::RightParen) {
            &mut []
        } else {
            self.expr_list()?
        };
        Ok(Expr::UnresolvedCall { name, arguments })
    }

    fn case(&mut self) -> Result<Expr<'a>> {
        let operand = if self.at(Kind::When) {
            None
        } else {
            Some(self.expr()?)
        };
        let mut arms = BumpVec::new_in(self.arena);
        while self.accept(Kind::When) {
            let when = self.expr()?;
            self.expect(Kind::Then)?;
            arms.push((when, self.expr()?));
        }
        if arms.is_empty() {
            return Err(Error::Syntax);
        }
        let otherwise = self.optional(Kind::Else)?;
        self.expect(Kind::EndCase)?;
        let arms = arms.into_bump_slice_mut();
        Ok(Expr::Case(self.arena.alloc(Case {
            operand,
            arms,
            otherwise,
        })))
    }
}
