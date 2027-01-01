//! Finds the points that match a filter, and what indexes would tell of their
//! number.
//!
//! A field index here is only a mark on the field. The columns are read so
//! fast that lists of slots for each value would not pay.

use multiversion::multiversion;

use crate::collection::{Collection, Schema};
use crate::column::{tags_of, Codes, Column};
use crate::error::{ensure, Fault, Result};
use crate::mask::Mask;
use crate::syntax::{Comparison, Filter};
use crate::value::{FieldType, Value};

/// The slots that match a filter.
pub struct Matches {
    /// Only live ones.
    pub slots: Mask,
    /// The number of live points that match, or a bound for it. `None` when
    /// the indexes cannot tell.
    pub estimate: Option<usize>,
}

#[derive(Clone, Copy)]
enum Operand {
    Id,
    Field(usize),
}

/// Checks the names and types of a filter and gives the slots that match.
pub fn matches(collection: &Collection, filter: Option<&Filter>) -> Result<Matches> {
    let live = &collection.points.live;
    let Some(filter) = filter else {
        return Ok(Matches {
            slots: live.clone(),
            estimate: None,
        });
    };
    let Matches { slots, estimate } = evaluate(collection, filter)?;
    Ok(Matches {
        slots: slots.and(live),
        estimate,
    })
}

/// The slots can have dead ones among them.
fn evaluate(collection: &Collection, filter: &Filter) -> Result<Matches> {
    let schema = &collection.schema;
    let unknown = |slots| Matches {
        slots,
        estimate: None,
    };
    Ok(match filter {
        Filter::Or(a, b) => {
            let (a, b) = (evaluate(collection, a)?, evaluate(collection, b)?);
            let estimate = a.estimate.zip(b.estimate).map(|(a, b)| a + b);
            Matches {
                slots: a.slots.or(&b.slots),
                estimate,
            }
        }
        Filter::And(a, b) => {
            let (a, b) = (evaluate(collection, a)?, evaluate(collection, b)?);
            let estimate = match (a.estimate, b.estimate) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            Matches {
                slots: a.slots.and(&b.slots),
                estimate,
            }
        }
        Filter::Not(inner) => unknown(evaluate(collection, inner)?.slots.not()),
        Filter::IsNull { name } => unknown(match operand(schema, name)?.0 {
            Operand::Id => Mask::empty(collection.points.len()),
            Operand::Field(field) => collection.columns[field].nulls(),
        }),
        Filter::Has { name, tag } => {
            let (operand, kind) = operand(schema, name)?;
            ensure(kind == FieldType::Tags, Fault::Type)?;
            let slots = with_value(collection, operand, |value| tags_of(value).contains(tag));
            counted(collection, operand, slots, true)
        }
        Filter::Compare {
            name,
            comparison,
            value,
        } => {
            let ordered = !matches!(comparison, Comparison::Equal | Comparison::NotEqual);
            let operand = comparable(schema, name, std::slice::from_ref(value), ordered)?;
            let slots = compare(collection, operand, *comparison, value);
            let is_known = match operand {
                Operand::Id => *comparison == Comparison::Equal,
                Operand::Field(_) => *comparison != Comparison::NotEqual,
            };
            counted(collection, operand, slots, is_known)
        }
        Filter::In { name, values } => {
            let operand = comparable(schema, name, values, false)?;
            let equal = |value| compare(collection, operand, Comparison::Equal, value);
            let none = Mask::empty(collection.points.len());
            let slots = values
                .iter()
                .map(equal)
                .fold(none, |all, slots| all.or(&slots));
            counted(collection, operand, slots, true)
        }
        Filter::Between { name, low, high } => {
            let operand = comparable(schema, name, &[low.clone(), high.clone()], true)?;
            let slots = if let (Value::Int(low), Value::Int(high)) = (low, high) {
                within(collection, operand, *low, *high)
            } else {
                with_value(collection, operand, |value| low <= value && value <= high)
            };
            counted(
                collection,
                operand,
                slots,
                matches!(operand, Operand::Field(_)),
            )
        }
    })
}

fn operand(schema: &Schema, name: &str) -> Result<(Operand, FieldType)> {
    if name == "id" {
        return Ok((Operand::Id, FieldType::Int));
    }
    let field = schema.field(name)?;
    Ok((Operand::Field(field), schema.fields[field].kind))
}

/// An operand that can be compared with the values.
fn comparable(schema: &Schema, name: &str, values: &[Value], ordered: bool) -> Result<Operand> {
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

/// Counts the matches of one test, when an index knows them.
fn counted(collection: &Collection, operand: Operand, slots: Mask, is_known: bool) -> Matches {
    let is_indexed = match operand {
        Operand::Id => true,
        Operand::Field(field) => collection.indexed[field],
    };
    if !(is_known && is_indexed) {
        return Matches {
            slots,
            estimate: None,
        };
    }
    let slots = slots.and(&collection.points.live);
    let estimate = Some(slots.count());
    Matches { slots, estimate }
}

fn compare(
    collection: &Collection,
    operand: Operand,
    comparison: Comparison,
    value: &Value,
) -> Mask {
    if let Value::Int(value) = *value {
        let above = value.checked_add(1);
        let below = value.checked_sub(1);
        let none = || Mask::empty(collection.points.len());
        let range = |low, high| within(collection, operand, low, high);
        return match comparison {
            Comparison::Equal => range(value, value),
            Comparison::NotEqual => {
                let less = compare(collection, operand, Comparison::Less, &Value::Int(value));
                less.or(&compare(
                    collection,
                    operand,
                    Comparison::Greater,
                    &Value::Int(value),
                ))
            }
            Comparison::Less => below.map_or_else(none, |below| range(i64::MIN, below)),
            Comparison::LessEqual => range(i64::MIN, value),
            Comparison::Greater => above.map_or_else(none, |above| range(above, i64::MAX)),
            Comparison::GreaterEqual => range(value, i64::MAX),
        };
    }
    if comparison == Comparison::Equal {
        return match operand {
            Operand::Field(field) => match &collection.columns[field] {
                Column::Coded(column) => match column.find(value) {
                    Some(code) => equal_to(&column.codes, code),
                    None => Mask::empty(column.codes.len()),
                },
                Column::Int(_) => Mask::empty(collection.points.len()),
            },
            Operand::Id => Mask::empty(collection.points.len()),
        };
    }
    with_value(collection, operand, |other| match comparison {
        Comparison::Equal => other == value,
        Comparison::NotEqual => other != value,
        Comparison::Less => other < value,
        Comparison::LessEqual => other <= value,
        Comparison::Greater => other > value,
        Comparison::GreaterEqual => other >= value,
    })
}

/// The slots whose number is not null and from `low` to `high`.
fn within(collection: &Collection, operand: Operand, low: i64, high: i64) -> Mask {
    match operand {
        Operand::Id => numbers_within(&collection.points.ids, low, high),
        Operand::Field(field) => match &collection.columns[field] {
            Column::Int(numbers) => {
                numbers_within(&numbers.values, low, high).and(&numbers.present)
            }
            Column::Coded(column) => Mask::empty(column.codes.len()),
        },
    }
}

/// The slots of a field with codes whose value is not null and passes a test.
fn with_value(collection: &Collection, operand: Operand, test: impl Fn(&Value) -> bool) -> Mask {
    let Operand::Field(field) = operand else {
        return Mask::empty(collection.points.len());
    };
    match &collection.columns[field] {
        Column::Int(_) => Mask::empty(collection.points.len()),
        Column::Coded(Codes { codes, values, .. }) => {
            let passes: Vec<bool> = values
                .iter()
                .map(|value| *value != Value::Null && test(value))
                .collect();
            Mask::of(codes, |code| passes[code as usize])
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512dq+avx512vl", "x86_64+avx2"))]
fn numbers_within(numbers: &[i64], low: i64, high: i64) -> Mask {
    Mask::of(numbers, |number| (low <= number) & (number <= high))
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512dq+avx512vl", "x86_64+avx2"))]
fn equal_to(codes: &[u32], wanted: u32) -> Mask {
    Mask::of(codes, |code| code == wanted)
}
