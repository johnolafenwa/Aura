//! Writes the value of a class as a JSON document in one pass.
//!
//! A derived `json.Codec` encodes by handing the whole value and the shape
//! of its type to [`encoded_value`], which writes the document's tape while
//! it walks the value. No dict, list, or variant is built on the way. The
//! shape's text is the one `json_typed_parts` documents.
//!
//! A value this walk does not write, such as one nested very deeply or one
//! that holds a float JSON has no number for, gives `None`. The generated
//! encoder then builds the document value by value.

use crate::diag::{Diagnostic, Result};
use crate::json_tape::{JsonNode, TapeBuilder};
use crate::json_typed_parts::{shapes_of, Field, Shape};
use crate::list_elements::ListElements;
use crate::native_runtime::FieldRead;
use crate::runtime_value::{
    optional_named, EnumVariantValue, InstanceValue, Value, VariantPayloads,
};

pub const ENCODED: &str = "json::__aura_encoded";

/// How deep a value may nest before the generated encoder takes it.
const MAX_DEPTH: usize = 100;

/// Appends `value`, whose type is `shape`, or gives `None` when it cannot.
/// The builder then holds an unfinished document.
fn write(
    tape: &mut TapeBuilder,
    shapes: &[Shape],
    shape: usize,
    value: &Value,
    depth: usize,
) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let below = depth + 1;
    match (&shapes[shape], value) {
        (Shape::Bool, Value::Bool(flag)) => tape.bool(*flag),
        (Shape::Int { .. }, Value::Int(number)) => tape.int(i64::try_from(number.as_i128()?).ok()?),
        (Shape::Float64, Value::Float(number)) if number.is_finite() => tape.float(*number),
        (Shape::Float32, Value::Float(number)) if number.is_finite() => {
            tape.float(f64::from(*number as f32))
        }
        (Shape::Str, Value::String(text)) => tape.string(text),
        (Shape::Value, value) => write_json(tape, value, depth)?,
        (Shape::List(item), Value::Vec(list)) => {
            let elements = &list.elements;
            tape.open(false, u32::try_from(elements.len()).ok()?);
            match (&shapes[*item], elements) {
                // Instances a list keeps in place are read there.
                (Shape::Class(fields), ListElements::Instances(_)) => {
                    for index in 0..elements.len() {
                        let field =
                            |name: &str| elements.instance_field(index, name)?.map(FieldRead::from);
                        write_fields(tape, shapes, fields, None, field, below)?;
                    }
                }
                _ => {
                    for element in elements.iter() {
                        write(tape, shapes, *item, &element, below)?;
                    }
                }
            }
            tape.close();
        }
        (Shape::Dict(item), Value::Map(dict)) => {
            tape.open(true, u32::try_from(dict.entries.len()).ok()?);
            for (key, value) in dict.entries.iter() {
                let Value::String(key) = key else {
                    return None;
                };
                tape.key(key);
                write(tape, shapes, *item, value, below)?;
            }
            tape.close();
        }
        (Shape::Tuple(items), Value::Tuple(tuple)) if items.len() == tuple.elements.len() => {
            tape.open(false, u32::try_from(items.len()).ok()?);
            for (item, element) in items.iter().zip(&tuple.elements) {
                write(tape, shapes, *item, element, below)?;
            }
            tape.close();
        }
        (Shape::Optional(item), Value::Union(union)) => match &*union.payload {
            Value::Unit => tape.null(),
            payload => write(tape, shapes, *item, payload, below)?,
        },
        (Shape::Union { members, nullable }, Value::Union(union)) => match &*union.payload {
            Value::Unit if *nullable => tape.null(),
            payload => {
                // The members have distinct JSON kinds, so a value fits one,
                // unless two are enums.
                let mut fitting = members
                    .iter()
                    .filter(|member| holds(&shapes[**member], payload));
                let member = *fitting.next()?;
                if fitting.next().is_some() {
                    return None;
                }
                write(tape, shapes, member, payload, below)?;
            }
        },
        (Shape::Class(fields), Value::Instance(InstanceValue { fields: held, .. })) => {
            write_fields(tape, shapes, fields, None, |name| held.get(name), below)?;
        }
        (Shape::Names(names), Value::EnumVariant(variant)) => {
            let name = variant.variant_name.as_str();
            names.iter().any(|known| known == name).then_some(())?;
            tape.string(name);
        }
        (Shape::Variants(variants), Value::EnumVariant(held)) => {
            let name = held.variant_name.as_str();
            let variant = variants.iter().find(|variant| variant.name == name)?;
            let mut payloads = 0..variant.fields.len();
            let payload = |_: &str| held.payloads.get(payloads.next()?).map(FieldRead::from);
            write_fields(tape, shapes, &variant.fields, Some(name), payload, below)?;
        }
        _ => return None,
    }
    Some(())
}

/// Appends an object of `fields`, each read by `field` in order, after the
/// variant tag `tag`.
fn write_fields<'v>(
    tape: &mut TapeBuilder,
    shapes: &[Shape],
    fields: &[Field],
    tag: Option<&str>,
    mut field: impl FnMut(&str) -> Option<FieldRead<'v>>,
    depth: usize,
) -> Option<()> {
    let count = fields.len() + usize::from(tag.is_some());
    tape.open(true, u32::try_from(count).ok()?);
    if let Some(tag) = tag {
        tape.key("type");
        tape.string(tag);
    }
    for Field { name, shape, .. } in fields {
        tape.key(name);
        write(tape, shapes, *shape, &*field(name)?, depth)?;
    }
    tape.close();
    Some(())
}

/// Whether `value` may be of the union member type `shape`.
fn holds(shape: &Shape, value: &Value) -> bool {
    matches!(
        (shape, value),
        (Shape::Bool, Value::Bool(_))
            | (Shape::Int { .. }, Value::Int(_))
            | (Shape::Float64 | Shape::Float32, Value::Float(_))
            | (Shape::Str, Value::String(_))
            | (Shape::List(_), Value::Vec(_))
            | (Shape::Tuple(_), Value::Tuple(_))
            | (Shape::Dict(_), Value::Map(_))
            | (Shape::Class(_), Value::Instance(_))
            | (Shape::Names(_) | Shape::Variants(_), Value::EnumVariant(_))
    )
}

/// Appends a copy of `value`, a `json.Value`.
fn write_json(tape: &mut TapeBuilder, value: &Value, depth: usize) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let Value::EnumVariant(EnumVariantValue {
        variant_name,
        payloads,
        ..
    }) = value
    else {
        return None;
    };
    if let VariantPayloads::Json(node) = payloads {
        tape.copy(node);
        return Some(());
    }
    let below = depth + 1;
    match (variant_name.as_str(), payloads.get(0).as_deref()) {
        ("Null", None) => tape.null(),
        ("Bool", Some(Value::Bool(flag))) => tape.bool(*flag),
        ("Int", Some(Value::Int(number))) => tape.int(i64::try_from(number.as_i128()?).ok()?),
        ("Float", Some(Value::Float(number))) if number.is_finite() => tape.float(*number),
        ("String", Some(Value::String(text))) => tape.string(text),
        ("Array", Some(Value::Vec(list))) => {
            tape.open(false, u32::try_from(list.elements.len()).ok()?);
            for element in list.elements.iter() {
                write_json(tape, &element, below)?;
            }
            tape.close();
        }
        ("Object", Some(Value::Map(dict))) => {
            tape.open(true, u32::try_from(dict.entries.len()).ok()?);
            for (key, value) in dict.entries.iter() {
                let Value::String(key) = key else {
                    return None;
                };
                tape.key(key);
                write_json(tape, value, below)?;
            }
            tape.close();
        }
        _ => return None,
    }
    Some(())
}

fn encoded(value: &Value, shape: &str) -> Option<JsonNode> {
    let shapes = shapes_of(shape)?;
    TapeBuilder::with(|tape| {
        tape.clear();
        if write(tape, &shapes, 0, value, 0).is_none() {
            tape.clear();
            return None;
        }
        Some(tape.finish())
    })
}

/// `json.__aura_encoded(value, shape)`: the document, or `None` when the
/// value has to be encoded the general way.
pub(crate) fn encoded_value(value: &Value, shape: &Value) -> Result<Value> {
    let Value::String(shape) = shape else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{ENCODED}` expects a `str` shape"),
        ));
    };
    let document = encoded(value, shape).map(JsonNode::into_value);
    Ok(optional_named("json.Value", document))
}

#[cfg(test)]
#[path = "json_typed_encode_tests.rs"]
mod tests;
