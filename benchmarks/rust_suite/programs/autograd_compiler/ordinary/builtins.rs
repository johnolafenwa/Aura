//! The built-in functions of the language.

use crate::elements::{Binary, Unary};
use crate::graph::Reduction;

#[derive(Clone, Copy, Debug)]
pub enum Builtin {
    Unary(Unary),
    Sigmoid,
    Silu,
    Square,
    Binary(Binary),
    Less,
    Reduce(Reduction),
    Mean,
    Softmax { log: bool },
    Permute,
    Reshape,
    Rename,
    Expand,
    Index,
    OneHot,
    Gather,
    Conv,
}

/// How many arguments a function takes.
pub enum Arity {
    Exactly(usize),
    AtLeastOne,
}

impl Builtin {
    pub fn find(name: &str) -> Option<Builtin> {
        Some(match name {
            "exp" => Builtin::Unary(Unary::Exp),
            "log" => Builtin::Unary(Unary::Log),
            "sqrt" => Builtin::Unary(Unary::Sqrt),
            "tanh" => Builtin::Unary(Unary::Tanh),
            "relu" => Builtin::Unary(Unary::Relu),
            "abs" => Builtin::Unary(Unary::Abs),
            "sigmoid" => Builtin::Sigmoid,
            "silu" => Builtin::Silu,
            "square" => Builtin::Square,
            "max" => Builtin::Binary(Binary::Max),
            "min" => Builtin::Binary(Binary::Min),
            "greater" => Builtin::Binary(Binary::Greater),
            "equal" => Builtin::Binary(Binary::Equal),
            "less" => Builtin::Less,
            "sum" => Builtin::Reduce(Reduction::Sum),
            "max_over" => Builtin::Reduce(Reduction::Max),
            "mean" => Builtin::Mean,
            "softmax" => Builtin::Softmax { log: false },
            "log_softmax" => Builtin::Softmax { log: true },
            "permute" => Builtin::Permute,
            "reshape" => Builtin::Reshape,
            "rename" => Builtin::Rename,
            "expand" => Builtin::Expand,
            "index" => Builtin::Index,
            "one_hot" => Builtin::OneHot,
            "gather" => Builtin::Gather,
            "conv" => Builtin::Conv,
            _ => return None,
        })
    }

    pub fn arity(self) -> Arity {
        match self {
            Builtin::Unary(_)
            | Builtin::Sigmoid
            | Builtin::Silu
            | Builtin::Square
            | Builtin::Index => Arity::Exactly(1),
            Builtin::Reduce(_) | Builtin::Mean | Builtin::Permute => Arity::AtLeastOne,
            Builtin::Conv => Arity::Exactly(6),
            _ => Arity::Exactly(2),
        }
    }
}
