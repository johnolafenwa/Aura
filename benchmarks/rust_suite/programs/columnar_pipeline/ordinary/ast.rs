//! The syntax tree of the pipeline language.

use crate::value::Type;

#[derive(Debug)]
pub enum Statement {
    Read {
        file: String,
        fields: Vec<FieldDef>,
        table: String,
    },
    Write {
        table: String,
        file: String,
        group: Option<i64>,
    },
    Open {
        file: String,
        table: String,
    },
    Let {
        table: String,
        pipeline: Pipeline,
    },
    Show(Pipeline),
    Save {
        pipeline: Pipeline,
        file: String,
    },
    Stats(String),
    Counters,
}

#[derive(Debug)]
pub struct FieldDef {
    pub name: String,
    pub type_name: String,
    pub required: bool,
}

#[derive(Debug)]
pub struct Pipeline {
    pub source: String,
    pub stages: Vec<Stage>,
}

#[derive(Debug)]
pub enum Stage {
    Where(Expr),
    Select(Vec<Named>),
    Derive(Vec<Named>),
    Join {
        kind: JoinKind,
        table: String,
        on: Vec<(String, String)>,
    },
    /// `agg` alone is a group without keys, but it always gives one row.
    Group {
        keys: Vec<String>,
        aggregates: Vec<Named>,
    },
    Agg(Vec<Named>),
    Sort(Vec<SortKey>),
    Limit {
        count: i64,
        offset: i64,
    },
    Distinct(Vec<String>),
    Window {
        by: Vec<String>,
        order: Vec<SortKey>,
        derive: Vec<Named>,
    },
    Union(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
    Semi,
    Anti,
}

#[derive(Debug)]
pub struct Named {
    pub name: String,
    pub expr: Expr,
}

#[derive(Debug)]
pub struct SortKey {
    pub name: String,
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i64),
    Dec(i64),
    Date(i64),
    Bool(bool),
    Str(String),
}

impl Literal {
    pub fn ty(&self) -> Type {
        match self {
            Literal::Int(_) => Type::Int,
            Literal::Dec(_) => Type::Dec,
            Literal::Date(_) => Type::Date,
            Literal::Bool(_) => Type::Bool,
            Literal::Str(_) => Type::Str,
        }
    }
}

#[derive(Debug)]
pub enum Expr {
    Null,
    Literal(Literal),
    Name(String),
    Call(String, Vec<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Arith(ArithOp, Box<Expr>, Box<Expr>),
    Compare(CompareOp, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Vec<Literal>),
    Between(Box<Expr>, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}
