//! A checked program: names are resolved and every expression has a type.

use crate::elements::{Binary, Unary};
use crate::fault::{fail, Checked, Position};
use crate::graph::Reduction;
use crate::numbers::LIMIT;
use crate::syntax::{self, Brackets, Operator};

/// A dimension, as its number in `Program::dims`.
pub type Dim = usize;
/// The dimensions of a value, in order.
pub type Type = Vec<Dim>;
/// The number of a parameter, `let`, `var` or loop in its function.
pub type Slot = usize;

#[derive(Debug)]
pub struct Dimension {
    pub name: String,
    pub size: usize,
}

#[derive(Debug, Default)]
pub struct Program {
    pub dims: Vec<Dimension>,
    pub constants: usize,
    pub functions: Vec<Function>,
}

#[derive(Debug)]
pub struct Function {
    pub tree: syntax::Function,
    /// Parameters, `let`s and `var`s in order.
    pub values: Vec<(String, Type)>,
    /// The number of the first `values` that are parameters. They have the first slots.
    pub parameters: usize,
    pub result: Type,
    pub slots: usize,
    pub body: Vec<Statement>,
}

#[derive(Debug)]
pub enum Statement {
    /// Defines or assigns a value.
    Set(Slot, Expr),
    For {
        at: Position,
        slot: Slot,
        from: Whole,
        to: Whole,
        body: Vec<Statement>,
    },
    Return(Expr),
}

#[derive(Debug)]
pub struct Expr {
    pub ty: Type,
    pub kind: ExprKind,
}

#[derive(Debug)]
pub enum ExprKind {
    Number(f32),
    Loop(Slot),
    Value(Slot),
    Unary(Unary, Box<Expr>),
    Sigmoid(Box<Expr>),
    Silu(Box<Expr>),
    Square(Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Less(Box<Expr>, Box<Expr>),
    Matmul(Box<Expr>, Box<Expr>),
    /// A part of a value: its axis and the position there.
    Pick {
        at: Position,
        value: Box<Expr>,
        axis: usize,
        position: Whole,
    },
    Reduce(Reduction, Box<Expr>, Vec<usize>),
    Mean(Box<Expr>, Vec<usize>),
    Softmax {
        log: bool,
        value: Box<Expr>,
        axis: usize,
    },
    Permute(Box<Expr>, Vec<usize>),
    Reshape(Box<Expr>),
    Rename(Box<Expr>),
    Expand(Box<Expr>),
    Index,
    OneHot(Box<Expr>),
    Gather(Box<Expr>, Box<Expr>),
    Conv {
        images: Box<Expr>,
        filters: Box<Expr>,
        stride: usize,
        pad: usize,
    },
    Call(usize, Vec<Expr>),
}

#[derive(Debug)]
pub enum Whole {
    Number(i64),
    Loop(Slot),
    Operation {
        operator: Operator,
        at: Position,
        left: Box<Whole>,
        right: Box<Whole>,
    },
}

impl Whole {
    /// The value, where `value_of` gives that of a loop name.
    pub fn evaluate(&self, value_of: &impl Fn(Slot) -> i64) -> Checked<i64> {
        match self {
            Whole::Number(value) => Ok(*value),
            Whole::Loop(slot) => Ok(value_of(*slot)),
            Whole::Operation {
                operator,
                at,
                left,
                right,
            } => {
                let a = left.evaluate(value_of)?;
                let b = right.evaluate(value_of)?;
                let value = match operator {
                    Operator::Add => a + b,
                    Operator::Sub => a - b,
                    Operator::Mul => a * b,
                    Operator::Div if b == 0 => return fail(*at, "division by zero"),
                    // `/` rounds down.
                    Operator::Div => a.div_euclid(b) - i64::from(b < 0 && a.rem_euclid(b) != 0),
                    Operator::Matmul => unreachable!("whole numbers have no `@`"),
                };
                if value.abs() > LIMIT {
                    return fail(*at, "whole number is out of range");
                }
                Ok(value)
            }
        }
    }
}

impl Program {
    pub fn function(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|f| f.tree.name.text == name)
    }

    pub fn size(&self, dim: Dim) -> usize {
        self.dims[dim].size
    }

    pub fn shape(&self, ty: &[Dim]) -> Vec<usize> {
        ty.iter().map(|&d| self.size(d)).collect()
    }

    /// The number of elements, or the largest number if it is too large.
    pub fn elements(&self, ty: &[Dim]) -> usize {
        ty.iter()
            .fold(1, |n: usize, &d| n.saturating_mul(self.size(d)))
    }

    /// The text of a type: `[a, b]`.
    pub fn show(&self, ty: &[Dim]) -> String {
        let names: Vec<&str> = ty.iter().map(|&d| self.dims[d].name.as_str()).collect();
        Brackets(&names).to_string()
    }

    /// The text of the `types` command.
    pub fn types(&self, function: &Function) -> String {
        let mut text = String::new();
        for (name, ty) in &function.values {
            text += &format!("{name}: {}\n", self.show(ty));
        }
        text + &format!("returns {}\n", self.show(&function.result))
    }
}
