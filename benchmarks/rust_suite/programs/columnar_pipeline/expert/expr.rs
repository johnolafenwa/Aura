//! Typed expressions. `eval` runs them.

use std::rc::Rc;

use crate::ast::{ArithOp, CompareOp};
use crate::error::{Error, Result};
use crate::value::Type;

/// A constant. `Int` holds the integer of an `int`, the hundredths of a `dec`
/// and the day number of a `date`.
#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Int(i64),
    Bool(bool),
    Str(Rc<str>),
    Float(f64),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub ty: Type,
    pub kind: ExprKind,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    /// A literal, or a null of the type.
    Constant(Value),
    Column(usize),
    /// A number converted to the type.
    Convert(Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// Both sides have the type of the result, except for dates and `%`.
    Arith(ArithOp, Box<Expr>, Box<Expr>),
    /// Both sides have one type.
    Compare(CompareOp, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Items),
    Between(Box<Expr>, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>),
    Call(Function, Vec<Expr>),
}

/// The list of an `in`, sorted.
#[derive(Debug, Clone)]
pub enum Items {
    Int(Vec<i64>),
    Float(Vec<f64>),
    Bool { with_false: bool, with_true: bool },
    Str(Vec<Rc<str>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Year,
    Month,
    Day,
    Weekday,
    MonthStart,
    Length,
    Lower,
    Upper,
    Substr,
    Contains,
    StartsWith,
    EndsWith,
    Replace,
    Text,
    ToInt,
    Abs,
    Sqrt,
    Least,
    Greatest,
    Coalesce,
    If,
}

impl Expr {
    fn operands(&self) -> Vec<&Expr> {
        match &self.kind {
            ExprKind::Constant(_) | ExprKind::Column(_) => Vec::new(),
            ExprKind::Convert(a)
            | ExprKind::Neg(a)
            | ExprKind::Not(a)
            | ExprKind::IsNull(a)
            | ExprKind::In(a, _) => vec![a],
            ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Arith(_, a, b)
            | ExprKind::Compare(_, a, b) => vec![a, b],
            ExprKind::Between(a, b, c) => vec![a, b, c],
            ExprKind::Call(_, arguments) => arguments.iter().collect(),
        }
    }

    /// Whether some row could make this an error, so that it must not run on
    /// rows that do not use it.
    pub fn can_fail(&self) -> bool {
        let here = match &self.kind {
            ExprKind::Convert(inner) => self.ty == Type::Dec && inner.ty == Type::Int,
            ExprKind::Neg(_) => self.ty != Type::Float,
            ExprKind::Arith(op, _, _) => self.ty != Type::Str && *op != ArithOp::Rem,
            ExprKind::Call(Function::Abs, _) => self.ty != Type::Float,
            ExprKind::Call(Function::ToInt, arguments) => arguments[0].ty == Type::Float,
            _ => false,
        };
        here || self.operands().into_iter().any(Expr::can_fail)
    }

    /// Whether this works on texts, which costs far more than on numbers.
    pub fn uses_text(&self) -> bool {
        self.ty == Type::Str || self.operands().into_iter().any(Expr::uses_text)
    }

    /// Adds the columns that this reads, each once.
    pub fn columns(&self, found: &mut Vec<usize>) {
        if let ExprKind::Column(index) = self.kind {
            if !found.contains(&index) {
                found.push(index);
            }
        }
        self.operands()
            .into_iter()
            .for_each(|operand| operand.columns(found));
    }

    /// The same expression with column `from` numbered 0.
    pub fn with_only_column(&self) -> Expr {
        let mut expr = self.clone();
        expr.renumber();
        expr
    }

    fn renumber(&mut self) {
        match &mut self.kind {
            ExprKind::Constant(_) => {}
            ExprKind::Column(index) => *index = 0,
            ExprKind::Convert(a)
            | ExprKind::Neg(a)
            | ExprKind::Not(a)
            | ExprKind::IsNull(a)
            | ExprKind::In(a, _) => a.renumber(),
            ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Arith(_, a, b)
            | ExprKind::Compare(_, a, b) => {
                a.renumber();
                b.renumber();
            }
            ExprKind::Between(a, b, c) => [a, b, c].into_iter().for_each(|e| e.renumber()),
            ExprKind::Call(_, arguments) => arguments.iter_mut().for_each(Expr::renumber),
        }
    }
}

pub fn finite(value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::Overflow)
    }
}

/// Converts a constant number of type `from` to the wider type `to`.
pub fn convert(value: Value, from: Type, to: Type) -> Result<Value> {
    match (value, from, to) {
        (Value::Int(v), Type::Int, Type::Dec) => {
            v.checked_mul(100).map(Value::Int).ok_or(Error::Overflow)
        }
        (Value::Int(v), Type::Int, Type::Float) => Ok(Value::Float(v as f64)),
        (Value::Int(v), Type::Dec, Type::Float) => Ok(Value::Float(v as f64 / 100.0)),
        (value, _, _) => Ok(value),
    }
}
