//! Readers that build a decoded value from its parts.
//!
//! `json.__typed_parts` checks a whole document against a type's shape
//! and gives the parts of the value in four lists (see
//! `aura_runtime::json_typed_parts`, which documents the shape's text).
//! This module writes the shape, and the functions that take the parts in
//! the same order and build the value. A type that holds a hand-written
//! codec or a type parameter has no such reader.

use std::collections::BTreeMap;

use super::JSON;

/// How one helper's type is read from the parts.
pub(super) enum Part {
    Bool,
    Int {
        name: &'static str,
        low: i64,
        high: i64,
    },
    Float64,
    Float32,
    Str,
    Value,
    List(usize),
    Dict(usize),
    Tuple(Vec<usize>),
    Optional(usize),
    Union {
        members: Vec<usize>,
        nullable: bool,
    },
    Class(Vec<PartField>),
    Names(Vec<String>),
    Variants(Vec<(String, Vec<PartField>)>),
}

/// A class field or a variant payload.
pub(super) struct PartField {
    pub(super) name: String,
    pub(super) helper: usize,
    /// The function that gives the field's default, if it has one.
    pub(super) default: Option<String>,
}

pub(super) struct Line {
    pub(super) ty: String,
    pub(super) line: Part,
}

impl Part {
    /// The helpers this part reads through, in order.
    fn uses(&self) -> Vec<usize> {
        match self {
            Part::Bool
            | Part::Int { .. }
            | Part::Float64
            | Part::Float32
            | Part::Str
            | Part::Value
            | Part::Names(_) => Vec::new(),
            Part::List(item) | Part::Dict(item) | Part::Optional(item) => vec![*item],
            Part::Tuple(items) | Part::Union { members: items, .. } => items.clone(),
            Part::Class(fields) => fields.iter().map(|field| field.helper).collect(),
            Part::Variants(variants) => variants
                .iter()
                .flat_map(|(_, fields)| fields.iter().map(|field| field.helper))
                .collect(),
        }
    }

    fn spell(&self, line_of: &dyn Fn(usize) -> usize) -> String {
        let all = |items: &[usize]| {
            items
                .iter()
                .map(|item| format!(" {}", line_of(*item)))
                .collect::<String>()
        };
        match self {
            Part::Bool => "b".to_string(),
            Part::Int { low, high, .. } => format!("i {low} {high}"),
            Part::Float64 => "d".to_string(),
            Part::Float32 => "f".to_string(),
            Part::Str => "s".to_string(),
            Part::Value => "v".to_string(),
            Part::List(item) => format!("l {}", line_of(*item)),
            Part::Dict(item) => format!("m {}", line_of(*item)),
            Part::Optional(item) => format!("o {}", line_of(*item)),
            Part::Tuple(items) => format!("t{}", all(items)),
            Part::Union { members, nullable } => {
                format!("u{}{}", all(members), if *nullable { " n" } else { "" })
            }
            Part::Class(fields) => fields.iter().fold("c".to_string(), |text, field| {
                let flag = if field.default.is_some() { "d" } else { "r" };
                format!("{text} {} {} {flag}", field.name, line_of(field.helper))
            }),
            Part::Names(names) => format!("w {}", names.join(" ")),
            Part::Variants(variants) => {
                variants
                    .iter()
                    .fold("e".to_string(), |text, (name, fields)| {
                        let fields = fields
                            .iter()
                            .map(|field| format!(" {} {}", field.name, line_of(field.helper)))
                            .collect::<String>();
                        format!("{text} | {name}{fields}")
                    })
            }
        }
    }
}

/// The shape text of the type helper `root` decodes, and every helper it
/// reads through. `None` when a part of the type cannot be read this way.
pub(super) fn table(lines: &BTreeMap<usize, Line>, root: usize) -> Option<(String, Vec<usize>)> {
    let mut order = vec![root];
    let mut at = 0;
    while at < order.len() {
        for used in lines.get(&order[at])?.line.uses() {
            if !order.contains(&used) {
                order.push(used);
            }
        }
        at += 1;
    }
    let line_of = |helper: usize| {
        order
            .iter()
            .position(|known| *known == helper)
            .expect("every used helper was added")
    };
    let text = order
        .iter()
        .map(|helper| lines[helper].line.spell(&line_of))
        .collect::<Vec<_>>()
        .join("\n");
    Some((text, order))
}

const LISTS: &str = "ints, floats, texts, values";

fn params(mode: &str) -> String {
    format!(
        "ints: {mode} list[int64], floats: {mode} list[float64], texts: {mode} list[str], values: {mode} list[{JSON}.Value]"
    )
}

/// The expression that reads one value of `helper`'s type.
fn read(lines: &BTreeMap<usize, Line>, helper: usize) -> String {
    match &lines[&helper].line {
        Part::Bool => format!("{JSON}.__next_int64(ints) != 0"),
        Part::Int { name, .. } => format!("{JSON}.__next_{name}(ints)"),
        Part::Float64 => format!("{JSON}.__next_float64(floats)"),
        Part::Float32 => format!("{JSON}.__next_float32(floats)"),
        Part::Str => format!("{JSON}.__next_str(texts)"),
        Part::Value => format!("{JSON}.__next_value(values)"),
        _ => format!("__aura_json_read_{helper}({LISTS})"),
    }
}

/// The lines that read `fields` into `p0`, `p1`, ..., and the arguments
/// that pass them on by name.
fn read_fields(
    lines: &BTreeMap<usize, Line>,
    fields: &[PartField],
    optional: &dyn Fn(usize) -> String,
) -> (Vec<String>, String) {
    let reads = fields
        .iter()
        .enumerate()
        .map(|(slot, field)| {
            let value = match field.default {
                Some(_) => format!("{}({LISTS})", optional(slot)),
                None => read(lines, field.helper),
            };
            format!("p{slot} = {value}")
        })
        .collect();
    let arguments = fields
        .iter()
        .enumerate()
        .map(|(slot, field)| format!("{}=p{slot}", field.name))
        .collect::<Vec<_>>()
        .join(", ");
    (reads, arguments)
}

/// The functions that read a value of `helper`'s type, or none for a type
/// that [`read`] spells in place.
pub(super) fn readers(lines: &BTreeMap<usize, Line>, helper: usize) -> Vec<String> {
    let Line { ty, line } = &lines[&helper];
    let mut functions = Vec::new();
    let mut body = Vec::new();
    match line {
        Part::Bool | Part::Int { .. } | Part::Float64 | Part::Float32 | Part::Str | Part::Value => {
            return functions
        }
        Part::List(item) => body.extend([
            format!("count = {JSON}.__next_int64(ints)"),
            format!("mut result: {ty} = []"),
            "for _ in range(count):".to_string(),
            format!("    result.append({})", read(lines, *item)),
            "return result".to_string(),
        ]),
        Part::Dict(item) => body.extend([
            format!("count = {JSON}.__next_int64(ints)"),
            format!("mut result: {ty} = {{}}"),
            "for _ in range(count):".to_string(),
            format!("    key = {JSON}.__next_str(texts)"),
            format!("    item = {}", read(lines, *item)),
            "    result[key] = item".to_string(),
            "return result".to_string(),
        ]),
        Part::Tuple(items) => {
            for (slot, item) in items.iter().enumerate() {
                body.push(format!("p{slot} = {}", read(lines, *item)));
            }
            let names = (0..items.len())
                .map(|slot| format!("p{slot}"))
                .collect::<Vec<_>>();
            body.push(match names.as_slice() {
                [only] => format!("return ({only},)"),
                names => format!("return ({})", names.join(", ")),
            });
        }
        Part::Optional(item) => body.extend([
            format!("if {JSON}.__next_int64(ints) == 0:"),
            "    return None".to_string(),
            format!("return {}", read(lines, *item)),
        ]),
        Part::Union { members, nullable } => {
            body.push(format!("member = {JSON}.__next_int64(ints)"));
            let last = members.len() - usize::from(!nullable);
            for (position, member) in members[..last].iter().enumerate() {
                body.push(format!("if member == {position}:"));
                body.push(format!("    return {}", read(lines, *member)));
            }
            body.push(match members.get(last) {
                Some(member) => format!("return {}", read(lines, *member)),
                None => "return None".to_string(),
            });
        }
        Part::Class(fields) => {
            for (slot, field) in fields.iter().enumerate() {
                if let Some(default) = &field.default {
                    functions.push(format!(
                        "def __aura_json_optional_{helper}_{slot}({}) -> {}:\n\
                         \x20   if {JSON}.__next_int64(ints) == 0:\n\
                         \x20       return {default}()\n\
                         \x20   return {}",
                        params("mut"),
                        lines[&field.helper].ty,
                        read(lines, field.helper)
                    ));
                }
            }
            let (reads, arguments) = read_fields(lines, fields, &|slot| {
                format!("__aura_json_optional_{helper}_{slot}")
            });
            body.extend(reads);
            body.push(format!("return {ty}({arguments})"));
        }
        Part::Names(names) => {
            body.push(format!("variant = {JSON}.__next_int64(ints)"));
            let last = names.len() - 1;
            for (position, name) in names[..last].iter().enumerate() {
                body.push(format!("if variant == {position}:"));
                body.push(format!("    return {ty}.{name}"));
            }
            body.push(format!("return {ty}.{}", names[last]));
        }
        Part::Variants(variants) => {
            body.push(format!("variant = {JSON}.__next_int64(ints)"));
            for (position, (name, fields)) in variants.iter().enumerate() {
                let (mut reads, arguments) = read_fields(lines, fields, &|_| {
                    unreachable!("a variant payload has no default")
                });
                reads.push(if fields.is_empty() {
                    format!("return {ty}.{name}")
                } else {
                    format!("return {ty}.{name}({arguments})")
                });
                // The last variant is the one left.
                if position + 1 < variants.len() {
                    body.push(format!("if variant == {position}:"));
                    body.extend(reads.iter().map(|line| format!("    {line}")));
                } else {
                    body.extend(reads);
                }
            }
        }
    }
    functions.push(format!(
        "def __aura_json_read_{helper}({}) -> {ty}:\n    {}",
        params("mut"),
        body.join("\n    ")
    ));
    functions
}

/// The function that reads a whole value of type `ty`. The first integer
/// only tells that the document fits.
pub(super) fn root_reader(root: usize, ty: &str) -> String {
    format!(
        "def __aura_json_root_{root}({}) -> {ty}:\n\
         \x20   mut left_ints = ints\n\
         \x20   mut left_floats = floats\n\
         \x20   mut left_texts = texts\n\
         \x20   mut left_values = values\n\
         \x20   {JSON}.__next_int64(left_ints)\n\
         \x20   return __aura_json_read_{root}(left_ints, left_floats, left_texts, left_values)",
        params("own")
    )
}
