//! What the parser produces, all in the statement's arena. The planner
//! resolves names in place, so that an expression has one form.

use std::cell::Cell;

use crate::error::Error;
use crate::plan::{QueryPlan, SubqueryResult};
use crate::value::{Arithmetic, Type, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

pub type Name<'a> = &'a [u8];

/// An expression in the arena.
pub type Boxed<'a> = &'a mut Expr<'a>;

pub enum Expr<'a> {
    Literal(Value<'a>),
    /// A position in the joined row.
    Column(u32),
    /// A position in the group's results.
    Aggregate(u32),
    Negate(Boxed<'a>),
    Not(Boxed<'a>),
    And(Boxed<'a>, Boxed<'a>),
    Or(Boxed<'a>, Boxed<'a>),
    Arithmetic(Arithmetic, Boxed<'a>, Boxed<'a>),
    Concat(Boxed<'a>, Boxed<'a>),
    Compare(Comparison, Boxed<'a>, Boxed<'a>),
    IsNull(Boxed<'a>),
    /// The value, the low bound and the high bound.
    Between(&'a mut [Boxed<'a>; 3]),
    InList(Boxed<'a>, &'a mut [Boxed<'a>]),
    InQuery(Boxed<'a>, &'a Subquery<'a>),
    Like(Boxed<'a>, Boxed<'a>),
    /// A scalar query or `EXISTS`.
    Subquery(&'a Subquery<'a>),
    Case(&'a mut Case<'a>),
    Cast(Boxed<'a>, Type),
    Call(Function, &'a mut [Boxed<'a>]),
    // These are gone once names are resolved.
    UnresolvedColumn {
        source: Option<Name<'a>>,
        name: Name<'a>,
    },
    UnresolvedCall {
        name: Name<'a>,
        arguments: &'a mut [Boxed<'a>],
    },
    UnresolvedAggregate(AggregateFunction, Option<Boxed<'a>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Abs,
    Length,
    Lower,
    Upper,
    Substr,
    Replace,
    Instr,
    Trim,
    Coalesce,
    NullIf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggregateFunction {
    CountRows,
    Count,
    CountDistinct,
    Sum,
    Average,
    Min,
    Max,
}

pub struct Case<'a> {
    pub operand: Option<Boxed<'a>>,
    pub arms: &'a mut [(Boxed<'a>, Boxed<'a>)],
    pub otherwise: Option<Boxed<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubqueryUse {
    Scalar,
    Exists,
    In,
}

/// A query inside an expression. It runs once, when it is first needed.
pub struct Subquery<'a> {
    pub usage: SubqueryUse,
    /// Taken by the planner.
    pub query: Cell<Option<&'a mut Query<'a>>>,
    pub plan: Cell<Option<&'a QueryPlan<'a>>>,
    pub result: Cell<Option<&'a SubqueryResult<'a>>>,
}

pub struct Query<'a> {
    pub selects: &'a mut [Select<'a>],
    pub order_by: &'a mut [OrderTerm<'a>],
    pub limit: Option<Boxed<'a>>,
    pub offset: Option<Boxed<'a>>,
}

pub struct OrderTerm<'a> {
    pub expr: Boxed<'a>,
    pub descending: bool,
}

pub struct Select<'a> {
    /// Whether it joins the selects before it with `UNION ALL`.
    pub union_all: bool,
    pub distinct: bool,
    pub items: &'a mut [Item<'a>],
    pub sources: &'a mut [Source<'a>],
    pub filter: Option<Boxed<'a>>,
    pub group_by: &'a mut [Boxed<'a>],
    pub having: Option<Boxed<'a>>,
}

pub enum Item<'a> {
    All,
    AllOf(Name<'a>),
    Expr {
        expr: Boxed<'a>,
        alias: Option<Name<'a>>,
    },
}

pub struct Source<'a> {
    pub kind: SourceKind<'a>,
    /// The alias, or the table's own name.
    pub name: Name<'a>,
    /// Whether it is the right side of a `LEFT JOIN`.
    pub left: bool,
    /// `None` for the first source.
    pub on: Option<Boxed<'a>>,
}

pub enum SourceKind<'a> {
    Table(Name<'a>),
    Derived(&'a mut Query<'a>),
}

pub struct ColumnDef<'a> {
    pub name: Name<'a>,
    pub ty: Type,
    pub primary_key: bool,
    pub not_null: bool,
    pub unique: bool,
    pub default: Option<Value<'a>>,
    pub check: Option<Boxed<'a>>,
}

pub struct CreateIndex<'a> {
    pub name: Name<'a>,
    pub table: Name<'a>,
    pub columns: &'a [Name<'a>],
    pub unique: bool,
}

pub enum InsertSource<'a> {
    Values(&'a mut [&'a mut [Boxed<'a>]]),
    Query(&'a mut Query<'a>),
}

pub enum Statement<'a> {
    CreateTable {
        name: Name<'a>,
        columns: &'a mut [ColumnDef<'a>],
        definition: &'a [u8],
    },
    CreateIndex {
        index: CreateIndex<'a>,
        definition: &'a [u8],
    },
    DropTable(Name<'a>),
    DropIndex(Name<'a>),
    Insert {
        table: Name<'a>,
        columns: Option<&'a [Name<'a>]>,
        source: InsertSource<'a>,
    },
    Update {
        table: Name<'a>,
        assignments: &'a mut [(Name<'a>, Boxed<'a>)],
        filter: Option<Boxed<'a>>,
    },
    Delete {
        table: Name<'a>,
        filter: Option<Boxed<'a>>,
    },
    Query(&'a mut Query<'a>),
    Explain(&'a mut Query<'a>),
    Begin,
    Commit,
    Rollback,
    Checkpoint,
}

impl Function {
    /// The function with a name and a number of arguments.
    pub fn find(name: &[u8], arguments: usize) -> Result<Function, Error> {
        let (function, count) = match name {
            b"abs" => (Function::Abs, 1),
            b"length" => (Function::Length, 1),
            b"lower" => (Function::Lower, 1),
            b"upper" => (Function::Upper, 1),
            b"substr" => (Function::Substr, 3),
            b"replace" => (Function::Replace, 3),
            b"instr" => (Function::Instr, 2),
            b"trim" => (Function::Trim, 1),
            b"coalesce" => (Function::Coalesce, arguments.max(1)),
            b"nullif" => (Function::NullIf, 2),
            _ => return Err(Error::NoSuchFunction),
        };
        if arguments == count {
            Ok(function)
        } else {
            Err(Error::NoSuchFunction)
        }
    }
}

impl AggregateFunction {
    /// The aggregate of one argument with a name.
    pub fn find(name: &[u8]) -> Option<AggregateFunction> {
        match name {
            b"count" => Some(AggregateFunction::Count),
            b"sum" => Some(AggregateFunction::Sum),
            b"avg" => Some(AggregateFunction::Average),
            b"min" => Some(AggregateFunction::Min),
            b"max" => Some(AggregateFunction::Max),
            _ => None,
        }
    }
}

impl<'a> Expr<'a> {
    /// Calls `visit` with this expression and every one inside it. The insides
    /// of subqueries and aggregate arguments are not included.
    pub fn walk(&self, visit: &mut dyn FnMut(&Expr<'a>)) {
        visit(self);
        match self {
            Expr::Literal(_)
            | Expr::Column(_)
            | Expr::Aggregate(_)
            | Expr::Subquery(_)
            | Expr::UnresolvedColumn { .. }
            | Expr::UnresolvedCall { .. }
            | Expr::UnresolvedAggregate(..) => {}
            Expr::Negate(a)
            | Expr::Not(a)
            | Expr::IsNull(a)
            | Expr::Cast(a, _)
            | Expr::InQuery(a, _) => a.walk(visit),
            Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::Arithmetic(_, a, b)
            | Expr::Concat(a, b)
            | Expr::Compare(_, a, b)
            | Expr::Like(a, b) => {
                a.walk(visit);
                b.walk(visit);
            }
            Expr::Between(parts) => parts.iter().for_each(|e| e.walk(visit)),
            Expr::InList(a, list) => {
                a.walk(visit);
                list.iter().for_each(|e| e.walk(visit));
            }
            Expr::Call(_, list) => list.iter().for_each(|e| e.walk(visit)),
            Expr::Case(case) => {
                for part in case.operand.iter().chain(&case.otherwise) {
                    part.walk(visit);
                }
                for (when, then) in case.arms.iter() {
                    when.walk(visit);
                    then.walk(visit);
                }
            }
        }
    }
}
