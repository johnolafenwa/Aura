//! Filters whose names and types are checked, and what the indexes know of
//! the points that match them.

use std::cmp::Ordering;
use std::ops::Bound;

use crate::collection::{Collection, Schema};
use crate::error::{ensure, Fault, Result};
use crate::syntax::{self, Comparison};
use crate::value::{FieldType, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Id,
    Field(usize),
}

#[derive(Debug)]
pub enum Filter {
    Or(Box<Filter>, Box<Filter>),
    And(Box<Filter>, Box<Filter>),
    Not(Box<Filter>),
    Compare {
        operand: Operand,
        comparison: Comparison,
        value: Value,
    },
    /// The values are ascending and different.
    In {
        operand: Operand,
        values: Vec<Value>,
    },
    Between {
        operand: Operand,
        low: Value,
        high: Value,
    },
    Has {
        field: usize,
        tag: Value,
    },
    IsNull {
        operand: Operand,
    },
}

impl Comparison {
    fn accepts(self, order: Ordering) -> bool {
        match self {
            Comparison::Equal => order.is_eq(),
            Comparison::NotEqual => order.is_ne(),
            Comparison::Less => order.is_lt(),
            Comparison::LessEqual => order.is_le(),
            Comparison::Greater => order.is_gt(),
            Comparison::GreaterEqual => order.is_ge(),
        }
    }
}

fn operand(schema: &Schema, name: &str) -> Result<(Operand, FieldType)> {
    if name == "id" {
        return Ok((Operand::Id, FieldType::Int));
    }
    let field = schema.field(name)?;
    Ok((Operand::Field(field), schema.fields[field].kind))
}

/// An operand that can be compared with the values.
fn comparable(schema: &Schema, name: &str, values: &[&Value], ordered: bool) -> Result<Operand> {
    let (operand, kind) = operand(schema, name)?;
    let allowed = match kind {
        FieldType::Int | FieldType::Text => true,
        FieldType::Bool => !ordered,
        FieldType::Tags => false,
    };
    ensure(
        allowed && values.iter().all(|value| value.fits(kind)),
        Fault::Type,
    )?;
    Ok(operand)
}

impl Filter {
    pub fn bind(schema: &Schema, filter: syntax::Filter) -> Result<Filter> {
        let bind = |filter: Box<syntax::Filter>| Filter::bind(schema, *filter).map(Box::new);
        Ok(match filter {
            syntax::Filter::Or(a, b) => Filter::Or(bind(a)?, bind(b)?),
            syntax::Filter::And(a, b) => Filter::And(bind(a)?, bind(b)?),
            syntax::Filter::Not(inner) => Filter::Not(bind(inner)?),
            syntax::Filter::Compare {
                name,
                comparison,
                value,
            } => {
                let ordered = !matches!(comparison, Comparison::Equal | Comparison::NotEqual);
                let operand = comparable(schema, &name, &[&value], ordered)?;
                Filter::Compare {
                    operand,
                    comparison,
                    value,
                }
            }
            syntax::Filter::In { name, mut values } => {
                let operand = comparable(schema, &name, &Vec::from_iter(&values), false)?;
                values.sort_unstable();
                values.dedup();
                Filter::In { operand, values }
            }
            syntax::Filter::Between { name, low, high } => {
                let operand = comparable(schema, &name, &[&low, &high], true)?;
                Filter::Between { operand, low, high }
            }
            syntax::Filter::Has { name, tag } => match operand(schema, &name)? {
                (Operand::Field(field), FieldType::Tags) => Filter::Has {
                    field,
                    tag: Value::Text(tag),
                },
                _ => return Err(Fault::Type),
            },
            syntax::Filter::IsNull { name } => Filter::IsNull {
                operand: operand(schema, &name)?.0,
            },
        })
    }

    pub fn matches(&self, collection: &Collection, slot: u32) -> bool {
        let compare = |operand: &Operand, value: &Value| match operand {
            Operand::Id => match value {
                Value::Int(value) => Some(collection.points.ids[slot as usize].cmp(value)),
                _ => None,
            },
            Operand::Field(field) => collection.columns[*field].compare(slot, value),
        };
        match self {
            Filter::Or(a, b) => a.matches(collection, slot) || b.matches(collection, slot),
            Filter::And(a, b) => a.matches(collection, slot) && b.matches(collection, slot),
            Filter::Not(inner) => !inner.matches(collection, slot),
            Filter::Compare {
                operand,
                comparison,
                value,
            } => compare(operand, value).is_some_and(|order| comparison.accepts(order)),
            Filter::In { operand, values } => values
                .iter()
                .any(|value| compare(operand, value) == Some(Ordering::Equal)),
            Filter::Between { operand, low, high } => {
                compare(operand, low).is_some_and(Ordering::is_ge)
                    && compare(operand, high).is_some_and(Ordering::is_le)
            }
            Filter::Has { field, tag } => match tag {
                Value::Text(tag) => collection.columns[*field].has_tag(slot, tag),
                _ => false,
            },
            Filter::IsNull { operand } => match operand {
                Operand::Id => false,
                Operand::Field(field) => collection.columns[*field].is_null(slot),
            },
        }
    }

    /// The number of live points that match, or a bound for it. `None` when
    /// the indexes cannot tell.
    pub fn estimate(&self, collection: &Collection) -> Option<usize> {
        match self {
            Filter::Or(a, b) => Some(a.estimate(collection)? + b.estimate(collection)?),
            Filter::And(a, b) => match (a.estimate(collection), b.estimate(collection)) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            _ => Some(
                self.indexed(collection)?
                    .iter()
                    .map(|slots| slots.len())
                    .sum(),
            ),
        }
    }

    /// The slots that the estimate counts, ascending and without repeats. All
    /// live points that match are among them.
    pub fn candidates(&self, collection: &Collection) -> Option<Vec<u32>> {
        let mut slots = match self {
            Filter::Or(a, b) => {
                let mut slots = a.candidates(collection)?;
                slots.extend(b.candidates(collection)?);
                slots
            }
            Filter::And(a, b) => {
                let smaller = match (a.estimate(collection), b.estimate(collection)) {
                    (Some(a_size), Some(b_size)) if b_size < a_size => b,
                    (None, _) => b,
                    _ => a,
                };
                return smaller.candidates(collection);
            }
            _ => self.indexed(collection)?.concat(),
        };
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    /// The lists of slots that match one test, if there is an index for it.
    fn indexed<'a>(&self, collection: &'a Collection) -> Option<Vec<&'a [u32]>> {
        let with_id = |value: &Value| match value {
            Value::Int(id) => collection.slots.get(id).map(std::slice::from_ref),
            _ => None,
        };
        let index = |operand: &Operand| match operand {
            Operand::Id => None,
            Operand::Field(field) => collection.field_indexes[*field].as_ref(),
        };
        let equal = |value| (Bound::Included(value), Bound::Included(value));
        let (index, (low, high)) = match self {
            Filter::Compare {
                operand: Operand::Id,
                comparison: Comparison::Equal,
                value,
            } => {
                return Some(with_id(value).into_iter().collect());
            }
            Filter::In {
                operand: Operand::Id,
                values,
            } => {
                return Some(values.iter().filter_map(with_id).collect());
            }
            Filter::In { operand, values } => {
                let index = index(operand)?;
                let lists = values.iter().flat_map(|value| {
                    let (low, high) = equal(value);
                    index.range(low, high)
                });
                return Some(lists.collect());
            }
            Filter::Compare {
                operand,
                comparison,
                value,
            } => {
                let bounds = match comparison {
                    Comparison::Equal => equal(value),
                    Comparison::NotEqual => return None,
                    Comparison::Less => (Bound::Unbounded, Bound::Excluded(value)),
                    Comparison::LessEqual => (Bound::Unbounded, Bound::Included(value)),
                    Comparison::Greater => (Bound::Excluded(value), Bound::Unbounded),
                    Comparison::GreaterEqual => (Bound::Included(value), Bound::Unbounded),
                };
                (index(operand)?, bounds)
            }
            Filter::Between { operand, low, high } => (
                index(operand)?,
                (Bound::Included(low), Bound::Included(high)),
            ),
            Filter::Has { field, tag } => (index(&Operand::Field(*field))?, equal(tag)),
            _ => return None,
        };
        Some(index.range(low, high))
    }
}

/// Whether a slot passes a filter that may be absent.
pub fn passes(filter: Option<&Filter>, collection: &Collection, slot: u32) -> bool {
    filter.is_none_or(|filter| filter.matches(collection, slot))
}
