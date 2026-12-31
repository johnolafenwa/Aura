//! Resolves the names in an expression and finds its type.

use crate::ast::{self, ArithOp, Literal};
use crate::error::{Error, Result};
use crate::expr::{convert, Expr, ExprKind, Function, Items, Value};
use crate::value::{Field, Type};

pub fn column_index(schema: &[Field], name: &str) -> Result<usize> {
    schema
        .iter()
        .position(|field| field.name == name)
        .ok_or(Error::NoSuchColumn)
}

/// A bound expression, or a `null` whose type depends on the context.
enum Bound {
    Null,
    Typed(Expr),
}

impl Bound {
    fn ty(&self) -> Option<Type> {
        match self {
            Bound::Null => None,
            Bound::Typed(expr) => Some(expr.ty),
        }
    }

    fn typed(self) -> Result<Expr> {
        match self {
            Bound::Null => Err(Error::Type),
            Bound::Typed(expr) => Ok(expr),
        }
    }

    /// The expression, if it is null or has exactly this type.
    fn expect(self, ty: Type) -> Result<Expr> {
        match self {
            Bound::Null => Ok(null(ty)),
            Bound::Typed(expr) if expr.ty == ty => Ok(expr),
            Bound::Typed(_) => Err(Error::Type),
        }
    }

    /// The expression converted to a common type found by `common_type`.
    fn convert_to(self, ty: Type) -> Expr {
        match self {
            Bound::Null => null(ty),
            Bound::Typed(expr) if expr.ty == ty => expr,
            Bound::Typed(expr) => {
                // One that does not fit is an error only if a row uses it.
                if let ExprKind::Constant(value) = &expr.kind {
                    if let Ok(value) = convert(value.clone(), expr.ty, ty) {
                        return new(ty, ExprKind::Constant(value));
                    }
                }
                new(ty, ExprKind::Convert(Box::new(expr)))
            }
        }
    }

    fn number(self) -> Result<Expr> {
        self.typed().and_then(|expr| {
            if expr.ty.is_number() {
                Ok(expr)
            } else {
                Err(Error::Type)
            }
        })
    }
}

fn new(ty: Type, kind: ExprKind) -> Expr {
    Expr { ty, kind }
}

fn null(ty: Type) -> Expr {
    new(ty, ExprKind::Constant(Value::Null))
}

fn wider(a: Type, b: Type) -> Result<Type> {
    match (a, b) {
        _ if a == b => Ok(a),
        _ if !a.is_number() || !b.is_number() => Err(Error::Type),
        (Type::Float, _) | (_, Type::Float) => Ok(Type::Float),
        _ => Ok(Type::Dec),
    }
}

/// The common type, where a `null` fits any. All nulls have none.
fn common_type(types: impl IntoIterator<Item = Option<Type>>) -> Result<Type> {
    let mut common = None;
    for ty in types.into_iter().flatten() {
        common = Some(common.map_or(Ok(ty), |common| wider(common, ty))?);
    }
    common.ok_or(Error::Type)
}

fn constant(literal: &Literal) -> Value {
    match literal {
        Literal::Int(v) | Literal::Dec(v) | Literal::Date(v) => Value::Int(*v),
        Literal::Bool(v) => Value::Bool(*v),
        Literal::Str(v) => Value::Str(v.as_str().into()),
    }
}

/// Sorts the items of a list, which all have one type and are not null.
fn sorted_items(items: Vec<Value>) -> Items {
    let mut sorted = match items.first() {
        Some(Value::Float(_)) => Items::Float(Vec::new()),
        Some(Value::Bool(_)) => Items::Bool {
            with_false: false,
            with_true: false,
        },
        Some(Value::Str(_)) => Items::Str(Vec::new()),
        _ => Items::Int(Vec::new()),
    };
    for item in items {
        match (&mut sorted, item) {
            (Items::Int(all), Value::Int(v)) => all.push(v),
            (Items::Float(all), Value::Float(v)) => all.push(v),
            (Items::Str(all), Value::Str(v)) => all.push(v),
            (Items::Bool { with_true, .. }, Value::Bool(true)) => *with_true = true,
            (Items::Bool { with_false, .. }, Value::Bool(false)) => *with_false = true,
            _ => unreachable!("the items are converted to one type"),
        }
    }
    match &mut sorted {
        Items::Int(all) => all.sort_unstable(),
        Items::Str(all) => all.sort_unstable(),
        Items::Float(_) | Items::Bool { .. } => {}
    }
    sorted
}

/// Binds an expression that must have a type of its own.
pub fn bind(expr: &ast::Expr, schema: &[Field]) -> Result<Expr> {
    bind_any(expr, schema)?.typed()
}

/// Binds the condition of a `where`.
pub fn bind_condition(expr: &ast::Expr, schema: &[Field]) -> Result<Expr> {
    bind_any(expr, schema)?.expect(Type::Bool)
}

fn bind_any(expr: &ast::Expr, schema: &[Field]) -> Result<Bound> {
    let any = |expr: &ast::Expr| bind_any(expr, schema);
    let condition = |expr: &ast::Expr| bind_condition(expr, schema).map(Box::new);
    let bound = match expr {
        ast::Expr::Null => return Ok(Bound::Null),
        ast::Expr::Literal(literal) => new(literal.ty(), ExprKind::Constant(constant(literal))),
        ast::Expr::Name(name) => {
            let index = column_index(schema, name)?;
            new(schema[index].ty, ExprKind::Column(index))
        }
        ast::Expr::Call(name, arguments) => {
            let arguments = arguments.iter().map(any).collect::<Result<Vec<_>>>();
            bind_call(name, arguments)?
        }
        ast::Expr::Neg(inner) => {
            let inner = any(inner)?.number()?;
            new(inner.ty, ExprKind::Neg(Box::new(inner)))
        }
        ast::Expr::Not(inner) => new(Type::Bool, ExprKind::Not(condition(inner)?)),
        ast::Expr::And(a, b) => new(Type::Bool, ExprKind::And(condition(a)?, condition(b)?)),
        ast::Expr::Or(a, b) => new(Type::Bool, ExprKind::Or(condition(a)?, condition(b)?)),
        ast::Expr::Arith(op, a, b) => bind_arithmetic(*op, any(a)?, any(b)?)?,
        ast::Expr::Compare(op, a, b) => {
            let (a, b) = (any(a)?, any(b)?);
            let ty = common_type([a.ty(), b.ty()])?;
            let (a, b) = (a.convert_to(ty), b.convert_to(ty));
            new(Type::Bool, ExprKind::Compare(*op, Box::new(a), Box::new(b)))
        }
        ast::Expr::In(inner, items) => {
            let inner = any(inner)?;
            let item_types = items.iter().map(|item| Some(item.ty()));
            let ty = common_type(item_types.chain([inner.ty()]))?;
            let items = items
                .iter()
                .map(|item| convert(constant(item), item.ty(), ty));
            let items = sorted_items(items.collect::<Result<_>>()?);
            new(
                Type::Bool,
                ExprKind::In(Box::new(inner.convert_to(ty)), items),
            )
        }
        ast::Expr::Between(inner, low, high) => {
            let (inner, low, high) = (any(inner)?, any(low)?, any(high)?);
            let ty = common_type([inner.ty(), low.ty(), high.ty()])?;
            let [inner, low, high] = [inner, low, high].map(|e| Box::new(e.convert_to(ty)));
            new(Type::Bool, ExprKind::Between(inner, low, high))
        }
        ast::Expr::IsNull(inner) => {
            new(Type::Bool, ExprKind::IsNull(Box::new(any(inner)?.typed()?)))
        }
    };
    Ok(Bound::Typed(bound))
}

fn bind_arithmetic(op: ArithOp, left: Bound, right: Bound) -> Result<Expr> {
    let (ty, left, right) = match (op, left.ty(), right.ty()) {
        (ArithOp::Add | ArithOp::Sub, Some(Type::Date), Some(Type::Int))
        | (ArithOp::Add, Some(Type::Date), None) => {
            (Type::Date, left.typed()?, right.expect(Type::Int)?)
        }
        (ArithOp::Sub, Some(Type::Date), _) | (ArithOp::Sub, _, Some(Type::Date)) => (
            Type::Int,
            left.expect(Type::Date)?,
            right.expect(Type::Date)?,
        ),
        (ArithOp::Rem, a, b) => {
            common_type([a, b])?;
            (Type::Int, left.expect(Type::Int)?, right.expect(Type::Int)?)
        }
        (_, a, b) => {
            let common = common_type([a, b])?;
            let ty = match op {
                ArithOp::Add if common == Type::Str => Type::Str,
                _ if !common.is_number() => return Err(Error::Type),
                ArithOp::Div => Type::Float,
                _ => common,
            };
            (ty, left.convert_to(ty), right.convert_to(ty))
        }
    };
    Ok(new(
        ty,
        ExprKind::Arith(op, Box::new(left), Box::new(right)),
    ))
}

fn bind_call(name: &str, arguments: Result<Vec<Bound>>) -> Result<Expr> {
    use Function::*;
    use Type::{Bool, Date, Dec, Float, Int, Str};

    // The functions whose arguments have fixed types.
    let fixed: Option<(Function, &[Type], Type)> = match name {
        "year" => Some((Year, &[Date], Int)),
        "month" => Some((Month, &[Date], Int)),
        "day" => Some((Day, &[Date], Int)),
        "weekday" => Some((Weekday, &[Date], Int)),
        "month_start" => Some((MonthStart, &[Date], Date)),
        "length" => Some((Length, &[Str], Int)),
        "lower" => Some((Lower, &[Str], Str)),
        "upper" => Some((Upper, &[Str], Str)),
        "substr" => Some((Substr, &[Str, Int, Int], Str)),
        "contains" => Some((Contains, &[Str, Str], Bool)),
        "starts_with" => Some((StartsWith, &[Str, Str], Bool)),
        "ends_with" => Some((EndsWith, &[Str, Str], Bool)),
        "replace" => Some((Replace, &[Str, Str, Str], Str)),
        _ => None,
    };
    if let Some((function, types, ty)) = fixed {
        let arguments = arguments?;
        if arguments.len() != types.len() {
            return Err(Error::Type);
        }
        let arguments = arguments
            .into_iter()
            .zip(types)
            .map(|(bound, &ty)| bound.expect(ty));
        return Ok(new(
            ty,
            ExprKind::Call(function, arguments.collect::<Result<_>>()?),
        ));
    }

    match name {
        "text" | "int" | "dec" | "float" | "abs" | "sqrt" => {
            let [argument] = exactly(arguments?)?;
            let argument = argument.typed()?;
            if name == "text" {
                return Ok(new(Str, ExprKind::Call(Text, vec![argument])));
            }
            let argument = Bound::Typed(argument).number()?;
            let ty = argument.ty;
            match name {
                "int" => Ok(new(Int, ExprKind::Call(ToInt, vec![argument]))),
                "dec" if ty == Float => Err(Error::Type),
                "dec" => Ok(Bound::Typed(argument).convert_to(Dec)),
                "float" => Ok(Bound::Typed(argument).convert_to(Float)),
                "abs" => Ok(new(ty, ExprKind::Call(Abs, vec![argument]))),
                _ => {
                    let argument = Bound::Typed(argument).convert_to(Float);
                    Ok(new(Float, ExprKind::Call(Sqrt, vec![argument])))
                }
            }
        }
        "least" | "greatest" => {
            let arguments: [Bound; 2] = exactly(arguments?)?;
            let function = if name == "least" { Least } else { Greatest };
            unified_call(function, None, arguments.into())
        }
        "coalesce" => {
            let arguments = arguments?;
            if arguments.len() < 2 {
                return Err(Error::Type);
            }
            unified_call(Coalesce, None, arguments)
        }
        "if" => {
            let [condition, a, b] = exactly(arguments?)?;
            unified_call(If, Some(condition.expect(Bool)?), vec![a, b])
        }
        _ => Err(Error::NoSuchFunction),
    }
}

fn exactly<const N: usize>(arguments: Vec<Bound>) -> Result<[Bound; N]> {
    arguments.try_into().map_err(|_| Error::Type)
}

/// A call that gives the common type of `values`.
fn unified_call(function: Function, first: Option<Expr>, values: Vec<Bound>) -> Result<Expr> {
    let ty = common_type(values.iter().map(Bound::ty))?;
    let values = values.into_iter().map(|value| value.convert_to(ty));
    Ok(new(
        ty,
        ExprKind::Call(function, first.into_iter().chain(values).collect()),
    ))
}

/// An aggregate of a group, a total or a partition.
#[derive(Debug, Clone)]
pub struct Aggregate {
    pub function: AggregateFunction,
    /// The argument, which only `count()` lacks.
    pub argument: Option<Expr>,
    pub ty: Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateFunction {
    Count,
    Distinct,
    Sum,
    Avg,
    Min,
    Max,
    First,
    Last,
}

#[derive(Debug, Clone)]
pub enum WindowFunction {
    RowNumber,
    Rank,
    RunningSum(Expr),
    /// `lag` for a negative distance, `lead` for a positive one.
    Shift(Expr, i64),
    Total(Aggregate),
}

impl WindowFunction {
    pub fn ty(&self) -> Type {
        match self {
            WindowFunction::RowNumber | WindowFunction::Rank => Type::Int,
            WindowFunction::RunningSum(expr) | WindowFunction::Shift(expr, _) => expr.ty,
            WindowFunction::Total(aggregate) => aggregate.ty,
        }
    }
}

const SCALAR_FUNCTIONS: [&str; 23] = [
    "year",
    "month",
    "day",
    "weekday",
    "month_start",
    "length",
    "lower",
    "upper",
    "substr",
    "contains",
    "starts_with",
    "ends_with",
    "replace",
    "text",
    "int",
    "dec",
    "float",
    "abs",
    "sqrt",
    "least",
    "greatest",
    "coalesce",
    "if",
];

/// The call that must stand where an aggregate or a window function is
/// expected. Any other expression has the wrong type there.
fn expect_call(expr: &ast::Expr) -> Result<(&str, &[ast::Expr])> {
    match expr {
        ast::Expr::Call(name, _) if SCALAR_FUNCTIONS.contains(&name.as_str()) => Err(Error::Type),
        ast::Expr::Call(name, arguments) => Ok((name, arguments)),
        _ => Err(Error::Type),
    }
}

pub fn bind_aggregate(expr: &ast::Expr, schema: &[Field]) -> Result<Aggregate> {
    let (name, arguments) = expect_call(expr)?;
    let function = match name {
        "count" => AggregateFunction::Count,
        "distinct" => AggregateFunction::Distinct,
        "sum" => AggregateFunction::Sum,
        "avg" => AggregateFunction::Avg,
        "min" => AggregateFunction::Min,
        "max" => AggregateFunction::Max,
        "first" => AggregateFunction::First,
        "last" => AggregateFunction::Last,
        _ => return Err(Error::NoSuchFunction),
    };
    let argument = match arguments {
        [] if function == AggregateFunction::Count => {
            return Ok(Aggregate {
                function,
                argument: None,
                ty: Type::Int,
            });
        }
        [argument] => bind(argument, schema)?,
        _ => return Err(Error::Type),
    };
    let ty = match function {
        AggregateFunction::Count | AggregateFunction::Distinct => Type::Int,
        AggregateFunction::First | AggregateFunction::Last => argument.ty,
        AggregateFunction::Sum if argument.ty.is_number() => argument.ty,
        AggregateFunction::Avg if argument.ty.is_number() => Type::Float,
        AggregateFunction::Min | AggregateFunction::Max if argument.ty != Type::Bool => argument.ty,
        _ => return Err(Error::Type),
    };
    Ok(Aggregate {
        function,
        argument: Some(argument),
        ty,
    })
}

pub fn bind_window(expr: &ast::Expr, schema: &[Field]) -> Result<WindowFunction> {
    let (name, arguments) = expect_call(expr)?;
    match (name, arguments) {
        ("row_number", []) => Ok(WindowFunction::RowNumber),
        ("rank", []) => Ok(WindowFunction::Rank),
        ("running_sum" | "total", [argument]) => {
            let argument = Bound::Typed(bind(argument, schema)?).number()?;
            Ok(if name == "running_sum" {
                WindowFunction::RunningSum(argument)
            } else {
                let ty = argument.ty;
                let function = AggregateFunction::Sum;
                WindowFunction::Total(Aggregate {
                    function,
                    argument: Some(argument),
                    ty,
                })
            })
        }
        ("lag" | "lead", [argument, ast::Expr::Literal(Literal::Int(distance))])
            if *distance >= 0 =>
        {
            let distance = if name == "lag" { -distance } else { *distance };
            Ok(WindowFunction::Shift(bind(argument, schema)?, distance))
        }
        ("row_number" | "rank" | "running_sum" | "total" | "lag" | "lead", _) => Err(Error::Type),
        _ => Err(Error::NoSuchFunction),
    }
}
