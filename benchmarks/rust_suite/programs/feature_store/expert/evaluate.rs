//! Evaluates expressions, a column at a time.

use crate::ast::Operator;
use crate::calendar;
use crate::column::{number_of, Column};
use crate::texts;
use crate::typing::{Expr, Function, Node};
use crate::value::{self, Type, Value};
use std::cmp::Ordering;

/// What an expression gives.
enum Operand<'a> {
    Input(&'a Column),
    Made(Column),
    /// The same value in each row. It is not null.
    Constant(i64),
}

impl Operand<'_> {
    /// The values as a column.
    fn into_column(self, kind: Type, rows: usize) -> Column {
        match self {
            Operand::Input(column) => column.clone(),
            Operand::Made(column) => column,
            Operand::Constant(number) => Column::repeat(kind, Some(number), rows),
        }
    }

    fn fixed(self, kind: Type, rows: usize) -> Self {
        match self {
            Operand::Constant(_) => Operand::Made(self.into_column(kind, rows)),
            other => other,
        }
    }

    /// The column of an operand that is not a constant.
    fn column(&self) -> &Column {
        match self {
            Operand::Input(column) => column,
            Operand::Made(column) => column,
            Operand::Constant(_) => panic!("a constant has no column"),
        }
    }
}

/// Evaluates an expression over `rows` rows of its input columns.
pub fn evaluate(expr: &Expr, inputs: &[&Column], rows: usize) -> Column {
    operand(expr, inputs, rows).into_column(expr.kind, rows)
}

fn is_constant(expr: &Expr) -> bool {
    let mut used = Vec::new();
    expr.used_columns(&mut used);
    used.is_empty()
}

fn operand<'a>(expr: &Expr, inputs: &[&'a Column], rows: usize) -> Operand<'a> {
    // What is the same for all rows is evaluated for one.
    if rows > 1 && !matches!(expr.node, Node::Literal(_)) && is_constant(expr) {
        let result = evaluate(expr, &[], 1);
        return match result.is_valid(0) {
            true => Operand::Constant(result.numbers[0]),
            false => Operand::Made(Column::repeat(expr.kind, None, rows)),
        };
    }
    // Every operand but the right one of a pair is made a column.
    let column = |expr: &Expr| operand(expr, inputs, rows).fixed(expr.kind, rows);
    Operand::Made(match &expr.node {
        Node::Column(place) => return Operand::Input(inputs[*place]),
        Node::Literal(value) => return Operand::Constant(number_of(value)),
        Node::ToReal(inner) => {
            let from = inner.kind;
            map(Type::Real, column(inner).column(), |n| {
                value::to_real(n, from)
            })
        }
        Node::Negate(inner) => map(expr.kind, column(inner).column(), |n| Some(-n)),
        Node::Not(inner) => map(Type::Bool, column(inner).column(), |n| Some(1 - n)),
        Node::IsNull(inner) => {
            let tests = match &column(inner).column().valid {
                Some(valid) => valid.iter().map(|&valid| i64::from(!valid)).collect(),
                None => vec![0; rows],
            };
            Column::from_numbers(Type::Bool, tests)
        }
        Node::Binary(operator, left, right) => {
            let of_texts = left.kind == Type::Str;
            let (left, right) = (column(left), operand(right, inputs, rows));
            binary(*operator, expr.kind, of_texts, left.column(), &right)
        }
        Node::Call(function, arguments) => {
            let arguments: Vec<Operand> = arguments.iter().map(column).collect();
            let arguments: Vec<&Column> = arguments.iter().map(Operand::column).collect();
            call(*function, expr.kind, &arguments)
        }
        Node::Bucket(number, bounds) => map(Type::Int, column(number).column(), |n| {
            Some(bounds.partition_point(|&bound| bound <= n) as i64)
        }),
    })
}

#[inline(always)]
fn map(kind: Type, operand: &Column, function: impl Fn(i64) -> Option<i64>) -> Column {
    let numbers = operand.numbers.iter();
    match &operand.valid {
        None => Column::from_options(kind, numbers.map(|&number| function(number))),
        Some(valid) => Column::from_options(
            kind,
            numbers
                .zip(valid)
                .map(|(&number, &valid)| if valid { function(number) } else { None }),
        ),
    }
}

#[inline(always)]
fn map_pairs(
    kind: Type,
    left: &Column,
    right: &Operand,
    function: impl Fn(i64, i64) -> Option<i64>,
) -> Column {
    let right = match right {
        Operand::Constant(b) => return map(kind, left, |a| function(a, *b)),
        other => other.column(),
    };
    let pairs = left.numbers.iter().zip(&right.numbers);
    if left.valid.is_none() && right.valid.is_none() {
        return Column::from_options(kind, pairs.map(|(&a, &b)| function(a, b)));
    }
    let results = pairs.enumerate().map(|(row, (&a, &b))| {
        if left.is_valid(row) && right.is_valid(row) {
            function(a, b)
        } else {
            None
        }
    });
    Column::from_options(kind, results)
}

fn binary(
    operator: Operator,
    kind: Type,
    of_texts: bool,
    left: &Column,
    right: &Operand,
) -> Column {
    use Operator::*;
    match operator {
        // A side that decides the result counts also when the other one is null.
        And | Or => {
            let deciding = i64::from(operator == Or);
            let value_of =
                |column: &Column, row: usize| column.is_valid(row).then(|| column.numbers[row]);
            let rows = 0..left.len();
            Column::from_options(
                kind,
                rows.map(|row| {
                    let b = match right {
                        Operand::Constant(b) => Some(*b),
                        other => value_of(other.column(), row),
                    };
                    match (value_of(left, row), b) {
                        (Some(a), _) if a == deciding => Some(a),
                        (_, Some(b)) if b == deciding => Some(b),
                        (Some(_), Some(_)) => Some(1 - deciding),
                        _ => None,
                    }
                }),
            )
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
        // Equal texts have equal numbers.
        Equal => map_pairs(kind, left, right, |a, b| Some(i64::from(a == b))),
        NotEqual => map_pairs(kind, left, right, |a, b| Some(i64::from(a != b))),
        _ if of_texts => map_pairs(kind, left, right, |a, b| {
            let order = texts::text(a).cmp(texts::text(b));
            Some(i64::from(match operator {
                Less => order == Ordering::Less,
                LessEqual => order != Ordering::Greater,
                Greater => order == Ordering::Greater,
                _ => order != Ordering::Less,
            }))
        }),
        Less => map_pairs(kind, left, right, |a, b| Some(i64::from(a < b))),
        LessEqual => map_pairs(kind, left, right, |a, b| Some(i64::from(a <= b))),
        Greater => map_pairs(kind, left, right, |a, b| Some(i64::from(a > b))),
        GreaterEqual => map_pairs(kind, left, right, |a, b| Some(i64::from(a >= b))),
    }
}

fn call(function: Function, kind: Type, arguments: &[&Column]) -> Column {
    let first = arguments[0];
    match function {
        Function::Ln => map(kind, first, |x| {
            if x <= 0 {
                return None;
            }
            value::real_of(value::float_of(x).ln())
        }),
        Function::Exp => map(kind, first, |x| match x {
            28_000_000.. => None,
            ..=-28_000_000 => Some(0),
            _ => value::real_of(value::float_of(x).exp()),
        }),
        Function::Sqrt => map(kind, first, |x| {
            if x < 0 {
                return None;
            }
            value::real_of(value::float_of(x).sqrt())
        }),
        Function::Abs => map(kind, first, |x| Some(x.abs())),
        Function::Round => map(kind, first, |x| Some((x + 500_000).div_euclid(1_000_000))),
        Function::Least => reduce(kind, arguments, i64::min),
        Function::Greatest => reduce(kind, arguments, i64::max),
        Function::Clip => {
            let raised = reduce(kind, &arguments[..2], i64::max);
            let high = Operand::Input(arguments[2]);
            map_pairs(kind, &raised, &high, |x, high| Some(x.min(high)))
        }
        Function::Coalesce => select(kind, first.len(), |row| {
            let mut arguments = arguments.iter().copied();
            arguments.find(|argument| argument.is_valid(row))
        }),
        Function::If => select(kind, first.len(), |row| {
            let holds = first.is_valid(row) && first.numbers[row] == 1;
            arguments.get(if holds { 1 } else { 2 }).copied()
        }),
        Function::Hour => map(kind, first, |time| Some(calendar::hour(time))),
        Function::Weekday => map(kind, first, |time| Some(calendar::weekday(time))),
        Function::Length => map(kind, first, |text| Some(texts::text(text).len() as i64)),
        Function::Lower => map(kind, first, |text| {
            Some(texts::number(&texts::text(text).to_ascii_lowercase()))
        }),
        Function::Contains => {
            let parts = Operand::Input(arguments[1]);
            map_pairs(kind, first, &parts, |text, part| {
                Some(i64::from(texts::text(text).contains(texts::text(part))))
            })
        }
        Function::Bucket => unreachable!("a node of its own"),
    }
}

fn reduce(kind: Type, arguments: &[&Column], choose: impl Fn(i64, i64) -> i64) -> Column {
    let mut result = arguments[0].clone();
    for argument in &arguments[1..] {
        let argument = Operand::Input(argument);
        result = map_pairs(kind, &result, &argument, |a, b| Some(choose(a, b)));
    }
    result
}

/// Takes each row from the column that `choose` gives, or null when it gives none.
#[inline(always)]
fn select<'a>(kind: Type, rows: usize, choose: impl Fn(usize) -> Option<&'a Column>) -> Column {
    let results = (0..rows).map(|row| {
        let column = choose(row)?;
        column.is_valid(row).then(|| column.numbers[row])
    });
    Column::from_options(kind, results)
}

/// Tells for each row if a condition is true, not false or null.
pub fn matches(condition: &Expr, inputs: &[&Column], rows: usize) -> Vec<bool> {
    let tests = operand(condition, inputs, rows).fixed(Type::Bool, rows);
    let tests = tests.column();
    (0..rows)
        .map(|row| (tests.numbers[row] == 1) & tests.is_valid(row))
        .collect()
}

/// The rows for which a test is true.
#[inline(always)]
pub fn choose_rows(rows: usize, test: impl Fn(usize) -> bool) -> Vec<u32> {
    let mut chosen = vec![0; rows];
    let mut count = 0;
    for row in 0..rows {
        chosen[count] = row as u32;
        count += usize::from(test(row));
    }
    chosen.truncate(count);
    chosen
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
