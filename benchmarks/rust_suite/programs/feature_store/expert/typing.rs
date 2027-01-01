//! Finds the names and types of an expression.

use crate::ast::{self, Literal, Operator};
use crate::error::{Error, Result};
use crate::value::{self, Type, Value};

/// An expression whose types are known. Operands are converted to the type
/// that the operator works on.
#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: Type,
    pub node: Node,
}

#[derive(Clone, Debug)]
pub enum Node {
    Literal(Value),
    /// The place of an input column.
    Column(usize),
    ToReal(Box<Expr>),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    IsNull(Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Call(Function, Vec<Expr>),
    /// How many of the ascending bounds are at most the number.
    Bucket(Box<Expr>, Vec<i64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Ln,
    Exp,
    Sqrt,
    Abs,
    Round,
    Least,
    Greatest,
    Clip,
    Coalesce,
    If,
    Bucket,
    Hour,
    Weekday,
    Length,
    Lower,
    Contains,
}

impl Function {
    fn find(name: &str) -> Option<Function> {
        Some(match name {
            "ln" => Function::Ln,
            "exp" => Function::Exp,
            "sqrt" => Function::Sqrt,
            "abs" => Function::Abs,
            "round" => Function::Round,
            "least" => Function::Least,
            "greatest" => Function::Greatest,
            "clip" => Function::Clip,
            "coalesce" => Function::Coalesce,
            "if" => Function::If,
            "bucket" => Function::Bucket,
            "hour" => Function::Hour,
            "weekday" => Function::Weekday,
            "length" => Function::Length,
            "lower" => Function::Lower,
            "contains" => Function::Contains,
            _ => return None,
        })
    }

    fn takes(self, arguments: usize) -> bool {
        match self {
            Function::Least | Function::Greatest | Function::Coalesce | Function::Bucket => {
                arguments >= 2
            }
            Function::If => arguments == 2 || arguments == 3,
            Function::Clip => arguments == 3,
            Function::Contains => arguments == 2,
            _ => arguments == 1,
        }
    }
}

/// The names that an expression sees, with their types. The place of a name is the
/// place of its column when the expression is evaluated.
#[derive(Default)]
pub struct Scope {
    pub names: Vec<(ScopeName, Type)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScopeName {
    Plain(String),
    /// `view.feature`
    Member(String, String),
}

impl Scope {
    fn find(&self, name: &ScopeName) -> Result<Expr> {
        let place = self.names.iter().position(|(known, _)| known == name);
        let place = place.ok_or(Error::Unknown)?;
        Ok(Expr {
            kind: self.names[place].1,
            node: Node::Column(place),
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.names
            .iter()
            .any(|(known, _)| matches!(known, ScopeName::Plain(known) if known == name))
    }

    pub fn add(&mut self, name: &str, kind: Type) {
        self.names.push((ScopeName::Plain(name.to_string()), kind));
    }

    /// Checks an expression and binds its names to columns.
    pub fn bind(&self, expr: &ast::Expr) -> Result<Expr> {
        match expr {
            ast::Expr::Literal(Literal { kind, value }) => Ok(Expr {
                kind: *kind,
                node: Node::Literal(value.clone()),
            }),
            ast::Expr::Name(name) => self.find(&ScopeName::Plain(name.clone())),
            ast::Expr::Member(view, name) => {
                self.find(&ScopeName::Member(view.clone(), name.clone()))
            }
            ast::Expr::Negate(operand) => {
                let operand = self.bind(operand)?;
                require(operand.kind.is_number())?;
                Ok(Expr {
                    kind: operand.kind,
                    node: Node::Negate(Box::new(operand)),
                })
            }
            ast::Expr::Not(operand) => {
                let operand = self.bind(operand)?;
                require(operand.kind == Type::Bool)?;
                Ok(Expr {
                    kind: Type::Bool,
                    node: Node::Not(Box::new(operand)),
                })
            }
            ast::Expr::IsNull(operand) => Ok(Expr {
                kind: Type::Bool,
                node: Node::IsNull(Box::new(self.bind(operand)?)),
            }),
            ast::Expr::Binary(operator, left, right) => {
                bind_binary(*operator, self.bind(left)?, self.bind(right)?)
            }
            ast::Expr::Call(name, arguments) => {
                let function = Function::find(name).ok_or(Error::Unknown)?;
                let bound = arguments
                    .iter()
                    .map(|argument| self.bind(argument))
                    .collect::<Result<Vec<_>>>()?;
                require(function.takes(bound.len()))?;
                match function {
                    Function::Bucket => bind_bucket(bound, &arguments[1..]),
                    _ => bind_call(function, bound),
                }
            }
        }
    }
}

fn require(condition: bool) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Type)
    }
}

/// The one type that values of these types have together.
fn common_type(types: impl Iterator<Item = Type> + Clone) -> Result<Type> {
    let first = types.clone().next().ok_or(Error::Type)?;
    if types.clone().all(|kind| kind == first) {
        return Ok(first);
    }
    require(types.clone().all(Type::is_number))?;
    Ok(Type::Real)
}

fn convert(expr: Expr, kind: Type) -> Expr {
    if expr.kind == kind {
        return expr;
    }
    Expr {
        kind: Type::Real,
        node: Node::ToReal(Box::new(expr)),
    }
}

/// Converts expressions to their common type.
fn unify(exprs: Vec<Expr>) -> Result<(Type, Vec<Expr>)> {
    let kind = common_type(exprs.iter().map(|expr| expr.kind))?;
    let converted = exprs.into_iter().map(|expr| convert(expr, kind)).collect();
    Ok((kind, converted))
}

fn bind_binary(operator: Operator, left: Expr, right: Expr) -> Result<Expr> {
    use Operator::*;
    let common = common_type([left.kind, right.kind].into_iter())?;
    let (operands, kind) = match operator {
        Or | And => {
            require(common == Type::Bool)?;
            (common, common)
        }
        Equal | NotEqual => (common, Type::Bool),
        Less | LessEqual | Greater | GreaterEqual => {
            require(common != Type::Bool)?;
            (common, Type::Bool)
        }
        Add | Subtract | Multiply if common == Type::Int => (common, common),
        Add | Subtract | Multiply | Divide => {
            require(common.is_number())?;
            (Type::Real, Type::Real)
        }
    };
    let (left, right) = (convert(left, operands), convert(right, operands));
    Ok(Expr {
        kind,
        node: Node::Binary(operator, Box::new(left), Box::new(right)),
    })
}

fn bind_call(function: Function, mut arguments: Vec<Expr>) -> Result<Expr> {
    let first = arguments[0].kind;
    let kind = match function {
        Function::Ln | Function::Exp | Function::Sqrt | Function::Round => {
            require(first.is_number())?;
            arguments = vec![convert(arguments.remove(0), Type::Real)];
            match function {
                Function::Round => Type::Int,
                _ => Type::Real,
            }
        }
        Function::Abs => {
            require(first.is_number())?;
            first
        }
        Function::Least | Function::Greatest | Function::Clip => {
            let (kind, converted) = unify(arguments)?;
            require(kind.is_number())?;
            arguments = converted;
            kind
        }
        Function::Coalesce => {
            let (kind, converted) = unify(arguments)?;
            arguments = converted;
            kind
        }
        Function::If => {
            require(first == Type::Bool)?;
            let (kind, mut converted) = unify(arguments.split_off(1))?;
            arguments.append(&mut converted);
            kind
        }
        Function::Hour | Function::Weekday => {
            require(first == Type::Time)?;
            Type::Int
        }
        Function::Length | Function::Lower => {
            require(first == Type::Str)?;
            match function {
                Function::Length => Type::Int,
                _ => Type::Str,
            }
        }
        Function::Contains => {
            require(first == Type::Str && arguments[1].kind == Type::Str)?;
            Type::Bool
        }
        Function::Bucket => unreachable!("bound with its bounds"),
    };
    Ok(Expr {
        kind,
        node: Node::Call(function, arguments),
    })
}

/// The number of a literal with an optional `-`.
fn bound_of(expr: &ast::Expr) -> Result<(i64, Type)> {
    let (literal, sign) = match expr {
        ast::Expr::Literal(literal) => (literal, 1),
        ast::Expr::Negate(operand) => match operand.as_ref() {
            ast::Expr::Literal(literal) => (literal, -1),
            _ => return Err(Error::Type),
        },
        _ => return Err(Error::Type),
    };
    match literal.value {
        Value::Number(number) if literal.kind.is_number() => Ok((sign * number, literal.kind)),
        _ => Err(Error::Type),
    }
}

fn bind_bucket(mut arguments: Vec<Expr>, bounds: &[ast::Expr]) -> Result<Expr> {
    let kind = common_type(arguments.iter().map(|argument| argument.kind))?;
    require(kind.is_number())?;
    let bounds = bounds
        .iter()
        .map(|bound| match bound_of(bound)? {
            (number, own) if own == kind => Ok(number),
            (number, own) => value::to_real(number, own).ok_or(Error::Type),
        })
        .collect::<Result<Vec<_>>>()?;
    require(bounds.is_sorted_by(|a, b| a < b))?;
    let number = convert(arguments.remove(0), kind);
    Ok(Expr {
        kind: Type::Int,
        node: Node::Bucket(Box::new(number), bounds),
    })
}

impl Expr {
    /// Adds the places of all columns that the expression uses.
    pub fn used_columns(&self, used: &mut Vec<usize>) {
        match &self.node {
            Node::Literal(_) => {}
            Node::Column(place) => used.push(*place),
            Node::ToReal(operand)
            | Node::Negate(operand)
            | Node::Not(operand)
            | Node::IsNull(operand)
            | Node::Bucket(operand, _) => operand.used_columns(used),
            Node::Binary(_, left, right) => {
                left.used_columns(used);
                right.used_columns(used);
            }
            Node::Call(_, arguments) => {
                for argument in arguments {
                    argument.used_columns(used);
                }
            }
        }
    }
}
