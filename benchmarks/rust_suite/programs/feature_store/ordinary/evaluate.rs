//! Evaluates expressions, a column at a time.

use crate::ast::Operator;
use crate::calendar;
use crate::column::{Column, Data};
use crate::typing::{Expr, Function, Node};
use crate::value::{self, Type, Value};
use std::borrow::Cow;

/// Evaluates an expression over `rows` rows of its input columns.
pub fn evaluate<'a>(expr: &Expr, inputs: &[&'a Column], rows: usize) -> Cow<'a, Column> {
    let operand = |expr: &Expr| evaluate(expr, inputs, rows);
    let column = match &expr.node {
        Node::Column(place) => return Cow::Borrowed(inputs[*place]),
        Node::Literal(value) => Column::repeat(expr.kind, Some(value), rows),
        Node::ToReal(inner) => {
            let from = inner.kind;
            map_numbers(Type::Real, &operand(inner), |n| value::to_real(n, from))
        }
        Node::Negate(inner) => map_numbers(expr.kind, &operand(inner), |n| Some(-n)),
        Node::Not(inner) => map_numbers(Type::Bool, &operand(inner), |n| Some(1 - n)),
        Node::IsNull(inner) => {
            let tests = operand(inner)
                .valid
                .iter()
                .map(|&v| i64::from(!v))
                .collect();
            Column::from_numbers(Type::Bool, tests)
        }
        Node::Binary(operator, left, right) => {
            binary(*operator, expr.kind, &operand(left), &operand(right))
        }
        Node::Call(function, arguments) => {
            let arguments: Vec<Cow<Column>> = arguments.iter().map(operand).collect();
            call(*function, expr.kind, &arguments)
        }
        Node::Bucket(number, bounds) => map_numbers(Type::Int, &operand(number), |n| {
            Some(bounds.partition_point(|&bound| bound <= n) as i64)
        }),
    };
    Cow::Owned(column)
}

fn map_numbers(kind: Type, operand: &Column, function: impl Fn(i64) -> Option<i64>) -> Column {
    let numbers = operand.numbers().iter().zip(&operand.valid);
    Column::from_options(
        kind,
        numbers.map(|(&number, &valid)| if valid { function(number) } else { None }),
    )
}

fn map_pairs(
    kind: Type,
    left: &Column,
    right: &Column,
    function: impl Fn(i64, i64) -> Option<i64>,
) -> Column {
    let left = left.numbers().iter().zip(&left.valid);
    let right = right.numbers().iter().zip(&right.valid);
    Column::from_options(
        kind,
        left.zip(right).map(|((&a, &a_valid), (&b, &b_valid))| {
            if a_valid && b_valid {
                function(a, b)
            } else {
                None
            }
        }),
    )
}

fn binary(operator: Operator, kind: Type, left: &Column, right: &Column) -> Column {
    use Operator::*;
    match operator {
        // A side that decides the result counts also when the other one is null.
        And | Or => {
            let deciding = i64::from(operator == Or);
            let pairs = (0..left.len()).map(|row| match (left.number(row), right.number(row)) {
                (Some(a), _) if a == deciding => Some(a),
                (_, Some(b)) if b == deciding => Some(b),
                (Some(_), Some(_)) => Some(1 - deciding),
                _ => None,
            });
            Column::from_options(kind, pairs)
        }
        Add => map_pairs(kind, left, right, |a, b| value::within_limit(a + b)),
        Subtract => map_pairs(kind, left, right, |a, b| value::within_limit(a - b)),
        Multiply if kind == Type::Int => map_pairs(kind, left, right, |a, b| {
            a.checked_mul(b).and_then(value::within_limit)
        }),
        Multiply => map_pairs(kind, left, right, |a, b| {
            value::real_of(value::float_of(a) * value::float_of(b))
        }),
        Divide => map_pairs(kind, left, right, |a, b| {
            if b == 0 {
                return None;
            }
            value::real_of(value::float_of(a) / value::float_of(b))
        }),
        Equal => compare(left, right, |order| order.is_eq()),
        NotEqual => compare(left, right, |order| order.is_ne()),
        Less => compare(left, right, |order| order.is_lt()),
        LessEqual => compare(left, right, |order| order.is_le()),
        Greater => compare(left, right, |order| order.is_gt()),
        GreaterEqual => compare(left, right, |order| order.is_ge()),
    }
}

fn compare(left: &Column, right: &Column, test: impl Fn(std::cmp::Ordering) -> bool) -> Column {
    match (&left.data, &right.data) {
        (Data::Texts(a), Data::Texts(b)) => {
            let tests = (0..left.len()).map(|row| {
                (left.valid[row] && right.valid[row]).then(|| i64::from(test(a[row].cmp(&b[row]))))
            });
            Column::from_options(Type::Bool, tests)
        }
        _ => map_pairs(Type::Bool, left, right, |a, b| {
            Some(i64::from(test(a.cmp(&b))))
        }),
    }
}

fn call(function: Function, kind: Type, arguments: &[Cow<Column>]) -> Column {
    let first = &arguments[0];
    match function {
        Function::Ln => map_numbers(kind, first, |x| {
            if x <= 0 {
                return None;
            }
            value::real_of(value::float_of(x).ln())
        }),
        Function::Exp => map_numbers(kind, first, |x| match x {
            28_000_000.. => None,
            ..=-28_000_000 => Some(0),
            _ => value::real_of(value::float_of(x).exp()),
        }),
        Function::Sqrt => map_numbers(kind, first, |x| {
            if x < 0 {
                return None;
            }
            value::real_of(value::float_of(x).sqrt())
        }),
        Function::Abs => map_numbers(kind, first, |x| Some(x.abs())),
        Function::Round => map_numbers(kind, first, |x| Some((x + 500_000).div_euclid(1_000_000))),
        Function::Least => reduce(kind, arguments, i64::min),
        Function::Greatest => reduce(kind, arguments, i64::max),
        Function::Clip => {
            let raised = reduce(kind, &arguments[..2], i64::max);
            map_pairs(kind, &raised, &arguments[2], |x, high| Some(x.min(high)))
        }
        Function::Coalesce => select(kind, first.len(), |row| {
            arguments
                .iter()
                .map(Cow::as_ref)
                .find(|argument| argument.valid[row])
        }),
        Function::If => select(kind, first.len(), |row| {
            let chosen = if first.number(row) == Some(1) { 1 } else { 2 };
            arguments.get(chosen).map(Cow::as_ref)
        }),
        Function::Hour => map_numbers(kind, first, |time| Some(calendar::hour(time))),
        Function::Weekday => map_numbers(kind, first, |time| Some(calendar::weekday(time))),
        Function::Length => {
            let texts = first.texts().iter().zip(&first.valid);
            let lengths = texts.map(|(text, &valid)| valid.then_some(text.len() as i64));
            Column::from_options(kind, lengths)
        }
        Function::Lower => Column {
            kind,
            valid: first.valid.clone(),
            data: Data::Texts(
                first
                    .texts()
                    .iter()
                    .map(|text| text.to_ascii_lowercase())
                    .collect(),
            ),
        },
        Function::Contains => {
            let (texts, parts) = (first.texts(), arguments[1].texts());
            let tests = (0..first.len()).map(|row| {
                let valid = first.valid[row] && arguments[1].valid[row];
                valid.then(|| i64::from(texts[row].contains(&parts[row])))
            });
            Column::from_options(kind, tests)
        }
        Function::Bucket => unreachable!("a node of its own"),
    }
}

fn reduce(kind: Type, arguments: &[Cow<Column>], choose: impl Fn(i64, i64) -> i64) -> Column {
    let mut result = arguments[0].clone().into_owned();
    for argument in &arguments[1..] {
        result = map_pairs(kind, &result, argument, |a, b| Some(choose(a, b)));
    }
    result
}

/// Takes each row from the column that `choose` gives, or null when it gives none.
fn select<'a>(kind: Type, rows: usize, choose: impl Fn(usize) -> Option<&'a Column>) -> Column {
    let mut result = Column::with_capacity(kind, rows);
    for row in 0..rows {
        result.push(choose(row).and_then(|column| column.value(row)));
    }
    result
}

/// Tells for each row if a condition is true, not false or null.
pub fn matches(condition: &Expr, inputs: &[&Column], rows: usize) -> Vec<bool> {
    let tests = evaluate(condition, inputs, rows);
    let numbers = tests.numbers().iter().zip(&tests.valid);
    numbers.map(|(&test, &valid)| valid && test == 1).collect()
}

/// A default or literal as a value of another type, when it fits there.
pub fn convert_default(value: &Value, from: Type, to: Type) -> Option<Value> {
    match (value, from, to) {
        _ if from == to => Some(value.clone()),
        (Value::Number(number), Type::Int, Type::Dec) => Some(Value::Number(number * 10_000)),
        (Value::Number(number), Type::Int | Type::Dec, Type::Real) => {
            value::to_real(*number, from).map(Value::Number)
        }
        _ => None,
    }
}
