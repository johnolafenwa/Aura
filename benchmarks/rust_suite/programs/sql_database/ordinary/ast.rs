//! What the parser produces.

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

#[derive(Debug)]
pub enum Expr {
    Literal(Value),
    Column {
        source: Option<String>,
        name: String,
    },
    Negate(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Arithmetic(Arithmetic, Box<Expr>, Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),
    Compare(Comparison, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>),
    Between {
        value: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
    },
    InList(Box<Expr>, Vec<Expr>),
    InQuery(Box<Expr>, Box<Query>),
    Like(Box<Expr>, Box<Expr>),
    Scalar(Box<Query>),
    Exists(Box<Query>),
    Case {
        operand: Option<Box<Expr>>,
        arms: Vec<(Expr, Expr)>,
        otherwise: Option<Box<Expr>>,
    },
    Cast(Box<Expr>, Type),
    /// A scalar function or an aggregate; names are resolved by the planner.
    Call {
        name: String,
        arguments: Vec<Expr>,
    },
    CountRows,
    CountDistinct(Box<Expr>),
}

#[derive(Debug)]
pub struct Query {
    pub first: Select,
    pub rest: Vec<Union>,
    pub order_by: Vec<OrderTerm>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}

#[derive(Debug)]
pub struct Union {
    pub all: bool,
    pub select: Select,
}

#[derive(Debug)]
pub struct OrderTerm {
    pub expr: Expr,
    pub descending: bool,
}

#[derive(Debug)]
pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub sources: Vec<Source>,
    pub filter: Option<Expr>,
    pub group_by: Vec<Expr>,
    pub having: Option<Expr>,
}

#[derive(Debug)]
pub enum Item {
    All,
    AllOf(String),
    Expr { expr: Expr, alias: Option<String> },
}

#[derive(Debug)]
pub struct Source {
    pub kind: SourceKind,
    /// The alias, or the table's own name.
    pub name: String,
    /// `None` for the first source.
    pub join: Option<Join>,
}

#[derive(Debug)]
pub enum SourceKind {
    Table(String),
    Derived(Query),
}

#[derive(Debug)]
pub struct Join {
    pub left: bool,
    pub on: Expr,
}

#[derive(Debug)]
pub struct ColumnDef {
    pub name: String,
    pub ty: Type,
    pub primary_key: bool,
    pub not_null: bool,
    pub unique: bool,
    pub default: Option<Value>,
    pub check: Option<Expr>,
}

#[derive(Debug)]
pub struct CreateIndex {
    pub name: String,
    pub table: String,
    pub columns: Vec<String>,
    pub unique: bool,
}

#[derive(Debug)]
pub enum InsertSource {
    Values(Vec<Vec<Expr>>),
    Query(Query),
}

#[derive(Debug)]
pub enum Statement {
    CreateTable {
        name: String,
        columns: Vec<ColumnDef>,
        definition: String,
    },
    CreateIndex {
        index: CreateIndex,
        definition: String,
    },
    DropTable(String),
    DropIndex(String),
    Insert {
        table: String,
        columns: Option<Vec<String>>,
        source: InsertSource,
    },
    Update {
        table: String,
        assignments: Vec<(String, Expr)>,
        filter: Option<Expr>,
    },
    Delete {
        table: String,
        filter: Option<Expr>,
    },
    Query(Query),
    Explain(Query),
    Begin,
    Commit,
    Rollback,
    Checkpoint,
}
