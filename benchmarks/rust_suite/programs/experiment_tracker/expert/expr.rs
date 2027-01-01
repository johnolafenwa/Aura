//! Checks expressions and calculates them for a run or a group of runs.

use crate::ast::{self, Arithmetic, Comparison};
use crate::error::{Fault, Result};
use crate::number::r9;
use crate::statistics::{deviation, median, Statistic};
use crate::store::Store;
use crate::tracker::Run;
use crate::value::{Literal, Value};
use std::borrow::Cow;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug)]
pub enum Field {
    Id,
    Name,
    State,
    Parent,
    Depth,
    Created,
    Ended,
    Duration,
    Artefacts,
}

#[derive(Clone, Copy, Debug)]
pub enum Function {
    Abs,
    Sqrt,
    Log10,
    Lower,
    Length,
    Coalesce,
    If,
}

#[derive(Clone, Copy, Debug)]
pub enum Aggregate {
    Count,
    Sum,
    Mean,
    Min,
    Max,
    Median,
    Deviation,
}

/// An expression whose names are known.
#[derive(Clone, Debug)]
pub enum Expr {
    Constant(Value<'static>),
    Field(Field),
    Param(String),
    Tag(String),
    Metric(String, Statistic),
    Call(Function, Vec<Expr>),
    /// The number of runs.
    Runs,
    Aggregate(Aggregate, Box<Expr>),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(Comparison, Box<Expr>, Box<Expr>),
    Calculate(Arithmetic, Box<Expr>, Box<Expr>),
    Matches(Box<Expr>, String),
    In(Box<Expr>, Vec<Literal>),
    IsMissing(Box<Expr>),
}

fn field(name: &str) -> Option<Field> {
    Some(match name {
        "id" => Field::Id,
        "name" => Field::Name,
        "state" => Field::State,
        "parent" => Field::Parent,
        "depth" => Field::Depth,
        "created" => Field::Created,
        "ended" => Field::Ended,
        "duration" => Field::Duration,
        "artefacts" => Field::Artefacts,
        _ => return None,
    })
}

fn aggregate(name: &str) -> Option<Aggregate> {
    Some(match name {
        "count" => Aggregate::Count,
        "sum" => Aggregate::Sum,
        "mean" => Aggregate::Mean,
        "min" => Aggregate::Min,
        "max" => Aggregate::Max,
        "median" => Aggregate::Median,
        "std" => Aggregate::Deviation,
        _ => return None,
    })
}

/// Checks the names and arguments of an expression for one run.
pub fn bind(expr: &ast::Expr) -> Result<Expr> {
    bind_with(expr, false)
}

/// The same for an expression that may hold aggregates.
pub fn bind_aggregate(expr: &ast::Expr) -> Result<Expr> {
    bind_with(expr, true)
}

pub fn bind_filter(filter: &Option<ast::Expr>) -> Result<Option<Expr>> {
    filter.as_ref().map(bind).transpose()
}

fn bind_with(expr: &ast::Expr, aggregates: bool) -> Result<Expr> {
    let bound = |expr: &ast::Expr| bind_with(expr, aggregates).map(Box::new);
    Ok(match expr {
        ast::Expr::Number(number) => Expr::Constant(Value::Real(number.real())),
        ast::Expr::Text(text) => Expr::Constant(Value::Text(Cow::Owned(text.clone()))),
        ast::Expr::Bool(value) => Expr::Constant(Value::Bool(*value)),
        ast::Expr::Plain(name) => Expr::Field(field(name).ok_or(Fault::NoField)?),
        ast::Expr::Param(name) => Expr::Param(name.clone()),
        ast::Expr::Tag(name) => Expr::Tag(name.clone()),
        ast::Expr::Metric(metric) => Expr::Metric(metric.name.clone(), metric.statistic),
        ast::Expr::Call(name, arguments) => return bind_call(name, arguments, aggregates),
        ast::Expr::Negate(a) => Expr::Negate(bound(a)?),
        ast::Expr::Not(a) => Expr::Not(bound(a)?),
        ast::Expr::And(a, b) => Expr::And(bound(a)?, bound(b)?),
        ast::Expr::Or(a, b) => Expr::Or(bound(a)?, bound(b)?),
        ast::Expr::Compare(op, a, b) => Expr::Compare(*op, bound(a)?, bound(b)?),
        ast::Expr::Calculate(op, a, b) => Expr::Calculate(*op, bound(a)?, bound(b)?),
        ast::Expr::Matches(a, pattern) => Expr::Matches(bound(a)?, pattern.clone()),
        ast::Expr::In(a, literals) => Expr::In(bound(a)?, literals.clone()),
        ast::Expr::IsMissing(a) => Expr::IsMissing(bound(a)?),
    })
}

fn bind_call(name: &str, arguments: &[ast::Expr], aggregates: bool) -> Result<Expr> {
    if let Some(aggregate) = aggregate(name) {
        if !aggregates {
            return Err(Fault::Type);
        }
        return match (aggregate, arguments) {
            (Aggregate::Count, []) => Ok(Expr::Runs),
            (_, [argument]) => Ok(Expr::Aggregate(aggregate, Box::new(bind(argument)?))),
            _ => Err(Fault::Type),
        };
    }
    let (function, fits) = match name {
        "abs" => (Function::Abs, arguments.len() == 1),
        "sqrt" => (Function::Sqrt, arguments.len() == 1),
        "log10" => (Function::Log10, arguments.len() == 1),
        "lower" => (Function::Lower, arguments.len() == 1),
        "length" => (Function::Length, arguments.len() == 1),
        "coalesce" => (Function::Coalesce, arguments.len() >= 2),
        "if" => (Function::If, arguments.len() == 3),
        _ => return Err(Fault::NoFunction),
    };
    if !fits {
        return Err(Fault::Type);
    }
    let arguments = arguments
        .iter()
        .map(|argument| bind_with(argument, aggregates));
    Ok(Expr::Call(function, arguments.collect::<Result<_>>()?))
}

/// Calculates expressions over the runs of a store.
#[derive(Clone, Copy)]
pub struct Evaluator<'a> {
    pub store: &'a Store,
}

impl<'a> Evaluator<'a> {
    pub fn run(self, expr: &'a Expr, run: &'a Run) -> Result<Value<'a>> {
        self.group(expr, &[run])
    }

    /// The runs of a project that a filter keeps.
    pub fn filter(self, project: usize, filter: &Option<Expr>) -> Result<Vec<&'a Run>> {
        let mut kept = Vec::new();
        for run in self.store.tracker.project_runs(project) {
            let keeps = match filter {
                // What it gives does not live longer than this check.
                Some(expr) => Evaluator { store: self.store }.run(expr, run)?.is_true(),
                None => true,
            };
            if keeps {
                kept.push(run);
            }
        }
        Ok(kept)
    }

    /// Calculates an expression for a row that stands for these runs.
    pub fn group<'b>(self, expr: &'b Expr, runs: &[&'b Run]) -> Result<Value<'b>>
    where
        'a: 'b,
    {
        Ok(match expr {
            Expr::Constant(value) => value.clone(),
            Expr::Runs => Value::Real(runs.len() as f64),
            Expr::Aggregate(aggregate, argument) => self.aggregate(*aggregate, argument, runs)?,
            Expr::Call(function, arguments) => self.call(*function, arguments, runs)?,
            Expr::Negate(a) => match self.group(a, runs)? {
                Value::Real(x) => Value::Real(-x),
                _ => Value::Missing,
            },
            Expr::Not(a) => Value::Bool(!self.group(a, runs)?.is_true()),
            Expr::And(a, b) => {
                Value::Bool(self.group(a, runs)?.is_true() && self.group(b, runs)?.is_true())
            }
            Expr::Or(a, b) => {
                Value::Bool(self.group(a, runs)?.is_true() || self.group(b, runs)?.is_true())
            }
            Expr::Compare(op, a, b) => {
                Value::Bool(compares(*op, &self.group(a, runs)?, &self.group(b, runs)?))
            }
            Expr::Calculate(op, a, b) => match (self.group(a, runs)?, self.group(b, runs)?) {
                (Value::Real(a), Value::Real(b)) => calculate(*op, a, b),
                _ => Value::Missing,
            },
            Expr::Matches(a, pattern) => match self.group(a, runs)? {
                Value::Text(text) => Value::Bool(matches(pattern, &text)),
                _ => Value::Bool(false),
            },
            Expr::In(a, literals) => {
                let value = self.group(a, runs)?;
                Value::Bool(
                    literals
                        .iter()
                        .any(|literal| value.equals(&literal.value())),
                )
            }
            Expr::IsMissing(a) => Value::Bool(self.group(a, runs)?.is_missing()),
            Expr::Field(_) | Expr::Param(_) | Expr::Tag(_) | Expr::Metric(..) => match runs {
                [] => Value::Missing,
                [run, ..] => self.fact(expr, run)?,
            },
        })
    }

    /// Something that a run has.
    fn fact<'b>(self, expr: &Expr, run: &'b Run) -> Result<Value<'b>> {
        Ok(match expr {
            Expr::Field(field) => Self::field(*field, run),
            Expr::Param(name) => run.params.get(name).map_or(Value::Missing, Literal::value),
            Expr::Tag(name) => run
                .tags
                .get(name)
                .map_or(Value::Missing, |text| Value::text(text)),
            Expr::Metric(name, statistic) => {
                Value::optional(self.statistic(run, name, *statistic)?)
            }
            _ => Value::Missing,
        })
    }

    fn field(field: Field, run: &Run) -> Value<'_> {
        Value::Real(match field {
            Field::Name => return Value::text(&run.name),
            Field::State => return Value::text(run.state.name()),
            Field::Id => run.id as f64,
            Field::Depth => run.depth as f64,
            Field::Created => run.created as f64,
            Field::Artefacts => run.artefacts.len() as f64,
            Field::Parent => return Value::optional(run.parent.map(|id| id as f64)),
            Field::Ended => return Value::optional(run.ended.map(|time| time as f64)),
            Field::Duration => {
                return Value::optional(
                    run.ended
                        .map(|time| (time as i64 - run.created as i64) as f64),
                );
            }
        })
    }

    /// A statistic of a run's metric, or nothing when it is missing.
    pub fn statistic(self, run: &Run, metric: &str, statistic: Statistic) -> Result<Option<f64>> {
        let Some(series) = run.metrics.get(metric) else {
            return Ok(None);
        };
        if let Some(known) = statistic.in_summary(&series.summary) {
            return Ok(known);
        }
        let points = self.store.good_points(series)?;
        Ok(statistic.in_points(&points))
    }

    fn call<'b>(
        self,
        function: Function,
        arguments: &'b [Expr],
        runs: &[&'b Run],
    ) -> Result<Value<'b>>
    where
        'a: 'b,
    {
        let first = self.group(&arguments[0], runs)?;
        Ok(match (function, first) {
            (Function::Abs, Value::Real(x)) => Value::Real(x.abs()),
            (Function::Sqrt, Value::Real(x)) if x >= 0.0 => Value::Real(x.sqrt()),
            (Function::Log10, Value::Real(x)) if x > 0.0 => Value::Real(r9(x.log10())),
            (Function::Lower, Value::Text(text)) => Value::Text(text.to_ascii_lowercase().into()),
            (Function::Length, Value::Text(text)) => Value::Real(text.chars().count() as f64),
            (Function::If, condition) => {
                let chosen = if condition.is_true() { 1 } else { 2 };
                self.group(&arguments[chosen], runs)?
            }
            (Function::Coalesce, mut value) => {
                for argument in &arguments[1..] {
                    if !value.is_missing() {
                        break;
                    }
                    value = self.group(argument, runs)?;
                }
                value
            }
            _ => Value::Missing,
        })
    }

    fn aggregate(
        self,
        aggregate: Aggregate,
        argument: &Expr,
        runs: &[&Run],
    ) -> Result<Value<'static>> {
        let mut reals = Vec::new();
        let mut present = 0;
        for run in runs {
            let value = self.group(argument, &[run])?;
            present += usize::from(!value.is_missing());
            if let Value::Real(x) = value {
                reals.push(x);
            }
        }
        if let Aggregate::Count = aggregate {
            return Ok(Value::Real(present as f64));
        }
        if reals.is_empty() {
            return Ok(Value::Missing);
        }
        let sum = reals.iter().fold(0.0, |sum, x| sum + x);
        let mean = sum / reals.len() as f64;
        Ok(Value::finite(match aggregate {
            Aggregate::Sum => sum,
            Aggregate::Mean => mean,
            Aggregate::Min => reals.into_iter().fold(f64::INFINITY, f64::min),
            Aggregate::Max => reals.into_iter().fold(f64::NEG_INFINITY, f64::max),
            Aggregate::Deviation => deviation(&reals, mean),
            Aggregate::Median | Aggregate::Count => {
                reals.sort_by(f64::total_cmp);
                median(&reals, |x| *x)
            }
        }))
    }
}

fn compares(op: Comparison, a: &Value, b: &Value) -> bool {
    let Some(order) = a.compare(b) else {
        return false;
    };
    match op {
        Comparison::Equal => order == Ordering::Equal,
        Comparison::Different => order != Ordering::Equal,
        _ if matches!(a, Value::Bool(_)) => false,
        Comparison::Less => order == Ordering::Less,
        Comparison::LessEqual => order != Ordering::Greater,
        Comparison::Greater => order == Ordering::Greater,
        Comparison::GreaterEqual => order != Ordering::Less,
    }
}

fn calculate(op: Arithmetic, a: f64, b: f64) -> Value<'static> {
    // A division by zero is never finite.
    Value::finite(match op {
        Arithmetic::Add => a + b,
        Arithmetic::Subtract => a - b,
        Arithmetic::Multiply => a * b,
        Arithmetic::Divide => a / b,
    })
}

/// Whether all of `text` fits a pattern of `*`, `?` and characters that stand for themselves.
pub fn matches(pattern: &str, text: &str) -> bool {
    let (mut pattern, mut text) = (pattern.chars(), text.chars());
    // The pattern after the last `*`, and the text from where it is tried.
    let mut again: Option<(std::str::Chars, std::str::Chars)> = None;
    loop {
        let before = text.clone();
        match (pattern.next(), text.next()) {
            (Some('*'), _) => {
                text = before;
                again = Some((pattern.clone(), text.clone()));
            }
            (Some('?'), Some(_)) => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            (_, None) => return false,
            _ => {
                let Some((after, from)) = &mut again else {
                    return false;
                };
                from.next();
                pattern = after.clone();
                text = from.clone();
            }
        }
    }
}
