//! The syntax tree, and its text.

use std::fmt::{self, Display, Formatter};

use crate::fault::Position;

#[derive(Clone, Debug)]
pub struct Name {
    pub text: String,
    pub at: Position,
}

#[derive(Debug)]
pub enum Item {
    Dim { name: Name, size: Whole },
    Const { name: Name, value: f32 },
    Function(Function),
}

#[derive(Debug)]
pub struct Function {
    pub name: Name,
    pub parameters: Vec<Parameter>,
    pub result: Vec<Name>,
    pub body: Vec<Statement>,
}

#[derive(Debug)]
pub struct Parameter {
    pub name: Name,
    pub dims: Vec<Name>,
}

#[derive(Debug)]
pub struct Statement {
    pub at: Position,
    pub kind: StatementKind,
}

#[derive(Debug)]
pub enum StatementKind {
    Define {
        name: Name,
        variable: bool,
        value: Expr,
    },
    Assign {
        name: Name,
        value: Expr,
    },
    For {
        name: Name,
        from: Whole,
        to: Whole,
        body: Vec<Statement>,
    },
    Return(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Matmul,
}

/// An expression. Its position is where errors about it are reported.
#[derive(Debug)]
pub struct Expr {
    pub at: Position,
    pub kind: ExprKind,
}

#[derive(Debug)]
pub enum ExprKind {
    Number {
        text: String,
        value: f32,
        whole: bool,
    },
    Name(String),
    Neg(Box<Expr>),
    Operation(Operator, Box<Expr>, Box<Expr>),
    Call(String, Vec<Argument>),
    Pick {
        value: Box<Expr>,
        dim: Name,
        position: Whole,
    },
}

#[derive(Debug)]
pub enum Argument {
    Dims { at: Position, names: Vec<Name> },
    Expr(Expr),
}

impl Argument {
    pub fn at(&self) -> Position {
        match self {
            Argument::Dims { at, .. } => *at,
            Argument::Expr(expr) => expr.at,
        }
    }
}

/// An expression of whole numbers.
#[derive(Debug)]
pub enum Whole {
    Number {
        text: String,
        value: i64,
    },
    Name(Name),
    Operation {
        operator: Operator,
        at: Position,
        left: Box<Whole>,
        right: Box<Whole>,
    },
}

/// Writes `items` with `, ` between them.
pub fn write_list<T: Display>(
    f: &mut Formatter,
    items: impl IntoIterator<Item = T>,
) -> fmt::Result {
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{item}")?;
    }
    Ok(())
}

/// A list in brackets: `[a, b]`.
pub struct Brackets<'a, T>(pub &'a [T]);

impl<T: Display> Display for Brackets<'_, T> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("[")?;
        write_list(f, self.0)?;
        f.write_str("]")
    }
}

impl Display for Name {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Display for Operator {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(match self {
            Operator::Add => "+",
            Operator::Sub => "-",
            Operator::Mul => "*",
            Operator::Div => "/",
            Operator::Matmul => "@",
        })
    }
}

impl Display for Whole {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Whole::Number { text, .. } => f.write_str(text),
            Whole::Name(name) => write!(f, "{name}"),
            Whole::Operation {
                operator,
                left,
                right,
                ..
            } => write!(f, "({left} {operator} {right})"),
        }
    }
}

impl Display for Expr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match &self.kind {
            ExprKind::Number { text, .. } => f.write_str(text),
            ExprKind::Name(name) => f.write_str(name),
            ExprKind::Neg(value) => write!(f, "-{value}"),
            ExprKind::Operation(operator, left, right) => {
                write!(f, "({left} {operator} {right})")
            }
            ExprKind::Call(name, arguments) => {
                write!(f, "{name}(")?;
                write_list(f, arguments)?;
                f.write_str(")")
            }
            ExprKind::Pick {
                value,
                dim,
                position,
            } => write!(f, "{value}[{dim} = {position}]"),
        }
    }
}

impl Display for Argument {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Argument::Dims { names, .. } => write!(f, "{}", Brackets(names)),
            Argument::Expr(expr) => write!(f, "{expr}"),
        }
    }
}

impl Display for Parameter {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.name, Brackets(&self.dims))
    }
}

fn write_block(f: &mut Formatter, body: &[Statement], depth: usize) -> fmt::Result {
    for statement in body {
        for _ in 0..depth {
            f.write_str("  ")?;
        }
        match &statement.kind {
            StatementKind::Define {
                name,
                variable,
                value,
            } => {
                let word = if *variable { "var" } else { "let" };
                writeln!(f, "{word} {name} = {value}")?;
            }
            StatementKind::Assign { name, value } => writeln!(f, "{name} = {value}")?,
            StatementKind::For {
                name,
                from,
                to,
                body,
            } => {
                writeln!(f, "for {name} in {from}..{to}")?;
                write_block(f, body, depth + 1)?;
            }
            StatementKind::Return(value) => writeln!(f, "return {value}")?,
        }
    }
    Ok(())
}

/// The text of the `tree` command.
impl Display for Function {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "fn {}(", self.name)?;
        write_list(f, &self.parameters)?;
        writeln!(f, ") -> {}", Brackets(&self.result))?;
        write_block(f, &self.body, 1)
    }
}
