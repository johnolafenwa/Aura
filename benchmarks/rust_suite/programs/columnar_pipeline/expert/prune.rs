//! Finds what a pipeline can leave unread in a stored table: whole groups
//! that no row of a `where` can come from, and columns that no stage names.

use std::collections::HashSet;

use crate::ast::{CompareOp, Expr, Literal, Named, Stage};
use crate::storage::{ChunkInfo, GroupInfo, Range};
use crate::value::{Field, Type};

/// A condition on one column that can rule out a group.
#[derive(Debug)]
pub struct Pruner {
    column: usize,
    test: Test,
}

#[derive(Debug)]
enum Test {
    Compare(CompareOp, Literal),
    Between(Literal, Literal),
    In(Vec<Literal>),
}

pub fn pruners(schema: &[Field], stages: &[Stage]) -> Vec<Pruner> {
    let mut found = Vec::new();
    for stage in stages {
        let Stage::Where(condition) = stage else {
            break;
        };
        add_pruners(condition, schema, &mut found);
    }
    found
}

fn add_pruners(condition: &Expr, schema: &[Field], found: &mut Vec<Pruner>) {
    let (name, test) = match condition {
        Expr::And(left, right) => {
            add_pruners(left, schema, found);
            add_pruners(right, schema, found);
            return;
        }
        Expr::Compare(CompareOp::Ne, _, _) => return,
        Expr::Compare(op, left, right) => match (&**left, &**right) {
            (Expr::Name(name), Expr::Literal(value)) => (name, Test::Compare(*op, value.clone())),
            (Expr::Literal(value), Expr::Name(name)) => {
                (name, Test::Compare(mirrored(*op), value.clone()))
            }
            _ => return,
        },
        Expr::Between(value, low, high) => match (&**value, &**low, &**high) {
            (Expr::Name(name), Expr::Literal(low), Expr::Literal(high)) => {
                (name, Test::Between(low.clone(), high.clone()))
            }
            _ => return,
        },
        Expr::In(value, items) => match &**value {
            Expr::Name(name) => (name, Test::In(items.clone())),
            _ => return,
        },
        _ => return,
    };
    let Some(column) = schema.iter().position(|field| field.name == *name) else {
        return;
    };
    let ty = schema[column].ty;
    let usable = |literal: &Literal| literal.ty() == ty;
    let applies = ty != Type::Bool
        && match &test {
            Test::Compare(_, value) => usable(value),
            Test::Between(low, high) => usable(low) && usable(high),
            Test::In(items) => items.iter().all(usable),
        };
    if applies {
        found.push(Pruner { column, test });
    }
}

/// The operator with its sides exchanged.
fn mirrored(op: CompareOp) -> CompareOp {
    match op {
        CompareOp::Lt => CompareOp::Gt,
        CompareOp::Le => CompareOp::Ge,
        CompareOp::Gt => CompareOp::Lt,
        CompareOp::Ge => CompareOp::Le,
        CompareOp::Eq | CompareOp::Ne => op,
    }
}

impl Pruner {
    /// Whether no row of the group can meet the condition.
    pub fn rules_out(&self, group: &GroupInfo) -> bool {
        let ChunkInfo {
            range: Some(range), ..
        } = &group.chunks[self.column]
        else {
            return true; // only nulls
        };
        // A text at the 16 byte limit may stand for a longer one. As the
        // smallest value the cut text is still a lower bound.
        match &self.test {
            Test::Compare(op, value) => match op {
                CompareOp::Eq => below(value, range) || above(value, range),
                CompareOp::Lt => !starts_below(range, value),
                CompareOp::Le => below(value, range),
                CompareOp::Gt => !ends_above(range, value),
                CompareOp::Ge => above(value, range),
                CompareOp::Ne => false,
            },
            Test::Between(low, high) => above(low, range) || below(high, range),
            Test::In(items) => items.iter().all(|v| below(v, range) || above(v, range)),
        }
    }
}

/// Whether `value` is less than every value in the range.
fn below(value: &Literal, range: &Range) -> bool {
    match (value, range) {
        (Literal::Int(v) | Literal::Dec(v) | Literal::Date(v), Range::Int { min, .. }) => v < min,
        (Literal::Str(v), Range::Str { min, .. }) => v.as_bytes() < min.as_slice(),
        _ => false,
    }
}

/// Whether `value` is greater than every value in the range.
fn above(value: &Literal, range: &Range) -> bool {
    match (value, range) {
        (Literal::Int(v) | Literal::Dec(v) | Literal::Date(v), Range::Int { max, .. }) => v > max,
        (Literal::Str(v), Range::Str { max, max_cut, .. }) => {
            v.as_bytes() > max.as_slice() && !(*max_cut && v.as_bytes().starts_with(max))
        }
        _ => false,
    }
}

/// Whether the smallest value can be less than `value`.
fn starts_below(range: &Range, value: &Literal) -> bool {
    match (value, range) {
        (Literal::Int(v) | Literal::Dec(v) | Literal::Date(v), Range::Int { min, .. }) => min < v,
        (Literal::Str(v), Range::Str { min, .. }) => min.as_slice() < v.as_bytes(),
        _ => true,
    }
}

/// Whether the largest value can be greater than `value`.
fn ends_above(range: &Range, value: &Literal) -> bool {
    match (value, range) {
        (Literal::Int(v) | Literal::Dec(v) | Literal::Date(v), Range::Int { max, .. }) => max > v,
        (Literal::Str(v), Range::Str { max, max_cut, .. }) => {
            max.as_slice() > v.as_bytes() || (*max_cut && v.as_bytes().starts_with(max))
        }
        _ => true,
    }
}

/// Marks the source columns whose names appear in the stages, up to the first
/// stage that makes new columns only.
pub fn needed_columns(schema: &[Field], stages: &[Stage]) -> Vec<bool> {
    let mut names = HashSet::new();
    for stage in stages {
        match stage {
            Stage::Where(condition) => add_names(condition, &mut names),
            Stage::Select(items) => {
                add_named(items, &mut names);
                return mark(schema, &names);
            }
            Stage::Derive(items) => add_named(items, &mut names),
            Stage::Join { on, .. } => {
                names.extend(
                    on.iter()
                        .flat_map(|(left, right)| [left.as_str(), right.as_str()]),
                );
            }
            Stage::Group { keys, aggregates } => {
                names.extend(keys.iter().map(String::as_str));
                add_named(aggregates, &mut names);
                return mark(schema, &names);
            }
            Stage::Agg(aggregates) => {
                add_named(aggregates, &mut names);
                return mark(schema, &names);
            }
            Stage::Sort(keys) => names.extend(keys.iter().map(|key| key.name.as_str())),
            Stage::Limit { .. } => {}
            Stage::Distinct(columns) if columns.is_empty() => break,
            Stage::Distinct(columns) => names.extend(columns.iter().map(String::as_str)),
            Stage::Window { by, order, derive } => {
                names.extend(by.iter().map(String::as_str));
                names.extend(order.iter().map(|key| key.name.as_str()));
                add_named(derive, &mut names);
            }
            Stage::Union(_) => break,
        }
    }
    vec![true; schema.len()]
}

fn mark(schema: &[Field], names: &HashSet<&str>) -> Vec<bool> {
    schema
        .iter()
        .map(|field| names.contains(field.name.as_str()))
        .collect()
}

fn add_named<'a>(items: &'a [Named], names: &mut HashSet<&'a str>) {
    for item in items {
        names.insert(&item.name);
        add_names(&item.expr, names);
    }
}

fn add_names<'a>(expr: &'a Expr, names: &mut HashSet<&'a str>) {
    match expr {
        Expr::Null | Expr::Literal(_) => {}
        Expr::Name(name) => {
            names.insert(name);
        }
        Expr::Call(_, arguments) => arguments.iter().for_each(|e| add_names(e, names)),
        Expr::Neg(inner) | Expr::Not(inner) | Expr::IsNull(inner) | Expr::In(inner, _) => {
            add_names(inner, names);
        }
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Arith(_, a, b) | Expr::Compare(_, a, b) => {
            add_names(a, names);
            add_names(b, names);
        }
        Expr::Between(a, b, c) => [a, b, c].into_iter().for_each(|e| add_names(e, names)),
    }
}
