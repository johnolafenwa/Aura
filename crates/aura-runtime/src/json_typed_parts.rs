//! Reads a parsed JSON document as the parts of a class.
//!
//! A derived `json.Codec` decodes a class by checking the whole document
//! against the type's shape in one pass here. The parts come back in four
//! lists: integers, floats, texts, and `json.Value`s. The generated reader
//! pops them in the order it builds the object, so it needs no `Result`,
//! no key comparison, and no box per field.
//!
//! A document that does not fit the shape, or does not lie in a tape, gives
//! no parts. The generated decoder then takes the document apart field by
//! field, which finds and reports the first error.
//!
//! The compiler writes a shape as one line per type. A line starts with a
//! letter and names other types by line number:
//!
//! | Line | Type |
//! | --- | --- |
//! | `b` | `bool` |
//! | `i LOW HIGH` | an integer in that range |
//! | `d`, `f` | `float64`, `float32` |
//! | `s`, `v` | `str`, `json.Value` |
//! | `l T`, `m T` | `list[T]`, `dict[str, T]` |
//! | `t T...` | a tuple |
//! | `o T` | `T \| None` |
//! | `u T... [n]` | a union, `n` when it holds `None` |
//! | `c NAME T FLAG...` | a class; `d` flags a field with a default, `r` one without |
//! | `w NAME...` | an enum without payloads |
//! | `e \| NAME [FIELD T]...` | an enum with payloads, `\|` before each variant |

use std::cell::RefCell;
use std::rc::Rc;

use crate::diag::{Diagnostic, Result};
use crate::json_tape::{JsonNode, JsonTag};
use crate::list_elements::ListElements;
use crate::runtime_value::{
    EnumVariantValue, SharedType, TupleValue, Value, VariantPayloads, VecValue,
};
use crate::text::Text;

pub const TYPED_PARTS: &str = "json::__aura_typed_parts";

/// How many shapes a thread keeps read.
const KEPT_SHAPES: usize = 16;

pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) shape: usize,
    has_default: bool,
}

pub(crate) struct Variant {
    pub(crate) name: String,
    pub(crate) fields: Vec<Field>,
}

pub(crate) enum Shape {
    Bool,
    Int { low: i64, high: i64 },
    Float64,
    Float32,
    Str,
    Value,
    List(usize),
    Dict(usize),
    Tuple(Vec<usize>),
    Optional(usize),
    Union { members: Vec<usize>, nullable: bool },
    Class(Vec<Field>),
    Names(Vec<String>),
    Variants(Vec<Variant>),
}

/// Reads the shape table the compiler wrote.
fn read_shapes(text: &str) -> Option<Vec<Shape>> {
    let shapes = text
        .lines()
        .map(read_shape)
        .collect::<Option<Vec<Shape>>>()?;
    let count = shapes.len();
    let known = |fields: &[Field]| fields.iter().all(|field| field.shape < count);
    (count > 0
        && shapes.iter().all(|shape| match shape {
            Shape::List(item) | Shape::Dict(item) | Shape::Optional(item) => *item < count,
            Shape::Tuple(items) | Shape::Union { members: items, .. } => {
                items.iter().all(|item| *item < count)
            }
            Shape::Class(fields) => known(fields),
            Shape::Variants(variants) => variants.iter().all(|variant| known(&variant.fields)),
            _ => true,
        }))
    .then_some(shapes)
}

fn read_shape(line: &str) -> Option<Shape> {
    let mut words = line.split(' ');
    let kind = words.next()?;
    let words = words.collect::<Vec<_>>();
    let index = |word: &&str| word.parse::<usize>().ok();
    Some(match (kind, words.as_slice()) {
        ("b", []) => Shape::Bool,
        ("i", [low, high]) => Shape::Int {
            low: low.parse().ok()?,
            high: high.parse().ok()?,
        },
        ("d", []) => Shape::Float64,
        ("f", []) => Shape::Float32,
        ("s", []) => Shape::Str,
        ("v", []) => Shape::Value,
        ("l", [item]) => Shape::List(index(item)?),
        ("m", [item]) => Shape::Dict(index(item)?),
        ("o", [item]) => Shape::Optional(index(item)?),
        ("t", items) => Shape::Tuple(items.iter().map(index).collect::<Option<_>>()?),
        ("u", [members @ .., "n"]) => Shape::Union {
            members: members.iter().map(index).collect::<Option<_>>()?,
            nullable: true,
        },
        ("u", members) => Shape::Union {
            members: members.iter().map(index).collect::<Option<_>>()?,
            nullable: false,
        },
        ("c", fields) => Shape::Class(
            fields
                .chunks(3)
                .map(|field| match field {
                    [name, shape, flag] => Some(Field {
                        name: name.to_string(),
                        shape: index(shape)?,
                        has_default: *flag == "d",
                    }),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        ),
        ("w", names) => Shape::Names(names.iter().map(|name| name.to_string()).collect()),
        ("e", ["|", rest @ ..]) => Shape::Variants(
            rest.split(|word| *word == "|")
                .map(|variant| {
                    let (name, fields) = variant.split_first()?;
                    Some(Variant {
                        name: name.to_string(),
                        fields: fields
                            .chunks(2)
                            .map(|field| match field {
                                [name, shape] => Some(Field {
                                    name: name.to_string(),
                                    shape: index(shape)?,
                                    has_default: false,
                                }),
                                _ => None,
                            })
                            .collect::<Option<_>>()?,
                    })
                })
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

type KeptShape = (Box<str>, Rc<Vec<Shape>>);

thread_local! {
    static SHAPES: RefCell<Vec<KeptShape>> = const { RefCell::new(Vec::new()) };
}

/// The shape table `text` spells, most recently used first.
pub(crate) fn shapes_of(text: &str) -> Option<Rc<Vec<Shape>>> {
    SHAPES.with_borrow_mut(|kept| {
        if let Some(at) = kept.iter().position(|(known, _)| **known == *text) {
            kept[..=at].rotate_right(1);
            return Some(Rc::clone(&kept[0].1));
        }
        let shapes = Rc::new(read_shapes(text)?);
        kept.truncate(KEPT_SHAPES - 1);
        kept.insert(0, (Box::from(text), Rc::clone(&shapes)));
        Some(shapes)
    })
}

/// The parts of a document, in the order the generated reader takes them.
#[derive(Default)]
struct Parts {
    ints: Vec<i64>,
    floats: Vec<f64>,
    texts: Vec<Text>,
    values: Vec<Value>,
}

/// Whether `number` converts to a float with a significand of `bits` bits
/// without rounding.
fn fits_significand(number: i64, bits: u32) -> bool {
    let magnitude = number.unsigned_abs();
    magnitude == 0 || magnitude >> magnitude.trailing_zeros() < 1 << bits
}

struct Reader<'a> {
    shapes: &'a [Shape],
    document: &'a JsonNode,
    parts: Parts,
}

impl Reader<'_> {
    /// Adds the parts of the node at `at`, or gives `None` when it does not
    /// fit `shape`.
    fn read(&mut self, shape: usize, at: u32) -> Option<()> {
        let shapes = self.shapes;
        let document = self.document;
        let tag = document.tag_at(at);
        match &shapes[shape] {
            Shape::Bool => match tag {
                JsonTag::True => self.parts.ints.push(1),
                JsonTag::False => self.parts.ints.push(0),
                _ => return None,
            },
            Shape::Int { low, high } => {
                let number = (tag == JsonTag::Int).then(|| document.int_at(at))?;
                if !(*low..=*high).contains(&number) {
                    return None;
                }
                self.parts.ints.push(number);
            }
            Shape::Float64 => self.float(tag, at, 53)?,
            Shape::Float32 => self.float(tag, at, 24)?,
            Shape::Str => {
                let text = document.str_at_index(at)?;
                self.parts.texts.push(Text::from(text));
            }
            Shape::Value => self.parts.values.push(document.value_at(at)),
            Shape::List(item) => {
                let count = (tag == JsonTag::Array).then(|| document.count_at(at))?;
                self.parts.ints.push(count as i64);
                let mut next = at + 1;
                for _ in 0..count {
                    self.read(*item, next)?;
                    next = document.after(next);
                }
            }
            Shape::Dict(item) => {
                let count = (tag == JsonTag::Object).then(|| document.count_at(at))?;
                self.parts.ints.push(count as i64);
                let mut key = at + 1;
                for _ in 0..count {
                    self.parts
                        .texts
                        .push(Text::from(document.str_at_index(key)?));
                    self.read(*item, key + 1)?;
                    key = document.after(key + 1);
                }
            }
            Shape::Tuple(items) => {
                if tag != JsonTag::Array || document.count_at(at) as usize != items.len() {
                    return None;
                }
                let mut next = at + 1;
                for item in items {
                    self.read(*item, next)?;
                    next = document.after(next);
                }
            }
            Shape::Optional(item) => {
                self.parts.ints.push(i64::from(tag != JsonTag::Null));
                if tag != JsonTag::Null {
                    self.read(*item, at)?;
                }
            }
            Shape::Union { members, nullable } => {
                if *nullable && tag == JsonTag::Null {
                    self.parts.ints.push(members.len() as i64);
                    return Some(());
                }
                let member = members
                    .iter()
                    .position(|member| fits_tag(&shapes[*member], tag))
                    .or_else(|| {
                        // Without an integer member, a whole number is a
                        // float member's.
                        (tag == JsonTag::Int).then(|| {
                            members.iter().position(|member| {
                                matches!(shapes[*member], Shape::Float64 | Shape::Float32)
                            })
                        })?
                    })?;
                self.parts.ints.push(member as i64);
                self.read(members[member], at)?;
            }
            Shape::Class(fields) => {
                if tag != JsonTag::Object {
                    return None;
                }
                self.fields(fields, at, None)?;
            }
            Shape::Names(names) => {
                let text = document.str_at_index(at)?;
                let name = names.iter().position(|name| name == text)?;
                self.parts.ints.push(name as i64);
            }
            Shape::Variants(variants) => {
                if tag != JsonTag::Object {
                    return None;
                }
                let mut key = at + 1;
                let tagged = (0..document.count_at(at)).find_map(|_| {
                    let value = key + 1;
                    let found = document.str_at_index(key) == Some("type");
                    key = document.after(value);
                    found.then_some(value)
                })?;
                let name = document.str_at_index(tagged)?;
                let variant = variants.iter().position(|variant| variant.name == name)?;
                self.parts.ints.push(variant as i64);
                self.fields(&variants[variant].fields, at, Some(tagged))?;
            }
        }
        Some(())
    }

    fn float(&mut self, tag: JsonTag, at: u32, bits: u32) -> Option<()> {
        let number = match tag {
            JsonTag::Float => f64::from_bits(self.document.int_at(at) as u64),
            JsonTag::Int => {
                let number = self.document.int_at(at);
                fits_significand(number, bits).then_some(number as f64)?
            }
            _ => return None,
        };
        // A float too large for `float32` is left to the reader that
        // reports it.
        if bits == 24 && !(number as f32).is_finite() {
            return None;
        }
        self.parts.floats.push(number);
        Some(())
    }

    /// Adds the parts of the object at `at` in the order of `fields`. The
    /// entry whose value is `skipped` is the variant tag.
    fn fields(&mut self, fields: &[Field], at: u32, skipped: Option<u32>) -> Option<()> {
        const INLINE: usize = 16;
        let mut inline = [0u32; INLINE];
        let mut heap = Vec::new();
        // The node of each field's value. Node 0 is the document's root,
        // which is no field's value.
        let found = if fields.len() <= INLINE {
            &mut inline[..fields.len()]
        } else {
            heap.resize(fields.len(), 0u32);
            &mut heap[..]
        };
        let count = self.document.count_at(at) as usize;
        if count > fields.len() + usize::from(skipped.is_some()) {
            return None;
        }
        let mut key = at + 1;
        let mut expected = 0;
        for _ in 0..count {
            let value = key + 1;
            if skipped != Some(value) {
                // Most writers keep the declared order, so the field after
                // the last one is tried first.
                let name = self.document.str_at_index(key)?;
                let field = (expected..fields.len())
                    .chain(0..expected.min(fields.len()))
                    .find(|field| fields[*field].name == name)?;
                found[field] = value;
                expected = field + 1;
            }
            key = self.document.after(value);
        }
        for (field, value) in fields.iter().zip(&*found) {
            if field.has_default {
                self.parts.ints.push(i64::from(*value != 0));
                if *value == 0 {
                    continue;
                }
            } else if *value == 0 {
                return None;
            }
            self.read(field.shape, *value)?;
        }
        Some(())
    }
}

/// Whether a node of `tag` is a union member of this shape. The members of
/// a union have distinct JSON kinds.
fn fits_tag(shape: &Shape, tag: JsonTag) -> bool {
    match shape {
        Shape::Bool => matches!(tag, JsonTag::True | JsonTag::False),
        Shape::Int { .. } => tag == JsonTag::Int,
        Shape::Float64 | Shape::Float32 => tag == JsonTag::Float,
        Shape::Str | Shape::Names(_) => tag == JsonTag::String,
        Shape::List(_) | Shape::Tuple(_) => tag == JsonTag::Array,
        Shape::Dict(_) | Shape::Class(_) | Shape::Variants(_) => tag == JsonTag::Object,
        Shape::Value | Shape::Optional(_) | Shape::Union { .. } => false,
    }
}

fn typed_parts(document: &JsonNode, shape: &str) -> Option<Parts> {
    let shapes = shapes_of(shape)?;
    let mut reader = Reader {
        shapes: &shapes,
        document,
        parts: Parts::default(),
    };
    // One word ahead of the parts tells a document that fits.
    reader.parts.ints.push(1);
    reader.read(0, document.index())?;
    let mut parts = reader.parts;
    // The reader takes each part from the end of its list.
    parts.ints.reverse();
    parts.floats.reverse();
    parts.texts.reverse();
    parts.values.reverse();
    Some(parts)
}

fn list(element_type: &str, elements: Option<ListElements>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named(element_type),
        elements: elements.unwrap_or_default(),
        str_view: Default::default(),
    })
}

fn parts_value(parts: Parts) -> Value {
    let Parts {
        ints,
        floats,
        texts,
        values,
    } = parts;
    let ints = (!ints.is_empty()).then(|| ListElements::Int64(ints.into()));
    let floats = (!floats.is_empty()).then(|| ListElements::Float64(floats.into()));
    let texts = (!texts.is_empty()).then(|| texts.into_iter().map(Value::String).collect());
    let values = (!values.is_empty()).then(|| ListElements::from(values));
    Value::Tuple(TupleValue {
        element_types: ["int64", "float64", "str", "json.Value"]
            .map(|element| {
                aura_core::types::Type::Named(
                    "list".to_string(),
                    vec![aura_core::types::Type::named(element)],
                )
            })
            .into_iter()
            .collect(),
        elements: vec![
            list("int64", ints),
            list("float64", floats),
            list("str", texts),
            list("json.Value", values),
        ],
    })
}

/// `json.__aura_typed_parts(value, shape)`: four empty lists when the value
/// does not fit.
pub(crate) fn typed_parts_value(value: &Value, shape: &Value) -> Result<Value> {
    let parts = match (value, shape) {
        (
            Value::EnumVariant(EnumVariantValue {
                payloads: VariantPayloads::Json(document),
                ..
            }),
            Value::String(shape),
        ) => typed_parts(document, shape),
        (Value::EnumVariant(_), Value::String(_)) => None,
        _ => {
            return Err(Diagnostic::coded(
                "AU4001",
                format!("`{TYPED_PARTS}` expects a `json.Value` and a `str`"),
            ))
        }
    };
    Ok(parts_value(parts.unwrap_or_default()))
}

#[cfg(test)]
#[path = "json_typed_parts_tests.rs"]
mod tests;
