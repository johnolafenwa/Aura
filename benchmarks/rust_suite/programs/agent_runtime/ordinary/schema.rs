//! Schemas of arguments: reading them and checking values.

use crate::value::{Object, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

const DEEPEST: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Any,
    Object,
    Array,
    String,
    Integer,
    Number,
    Boolean,
}

impl Kind {
    fn from_word(word: &str) -> Option<Kind> {
        Some(match word {
            "object" => Kind::Object,
            "array" => Kind::Array,
            "string" => Kind::String,
            "integer" => Kind::Integer,
            "number" => Kind::Number,
            "boolean" => Kind::Boolean,
            "any" => Kind::Any,
            _ => return None,
        })
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Object => "object",
            Kind::Array => "array",
            Kind::String => "string",
            Kind::Integer => "integer",
            Kind::Number => "number",
            Kind::Boolean => "boolean",
            Kind::Any => "any",
        }
    }

    fn fits(self, value: &Value) -> bool {
        match self {
            Kind::Any => true,
            Kind::Object => matches!(value, Value::Object(_)),
            Kind::Array => matches!(value, Value::List(_)),
            Kind::String => matches!(value, Value::Text(_)),
            Kind::Integer => matches!(value, Value::Int(_)),
            Kind::Number => matches!(value, Value::Int(_) | Value::Float(_)),
            Kind::Boolean => matches!(value, Value::Bool(_)),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Schema {
    kind: Kind,
    default: Option<Value>,
    choices: Option<Vec<Value>>,
    /// The bounds of a number, or of the length of a text or list.
    least: Option<Value>,
    most: Option<Value>,
    items: Option<Box<Schema>>,
    properties: BTreeMap<String, Schema>,
    required: Vec<String>,
    closed: bool,
}

impl Schema {
    /// Reads a schema. A fault is the path of the first thing that is wrong.
    pub fn read(value: &Value) -> Result<Schema, String> {
        Schema::read_at(value, "$", 0)
    }

    fn read_at(value: &Value, path: &str, depth: usize) -> Result<Schema, String> {
        let own_fault = || path.to_string();
        if depth == DEEPEST {
            return Err(own_fault());
        }
        let entries = value.as_object().ok_or_else(own_fault)?;
        let kind = entries
            .get("type")
            .and_then(Value::as_text)
            .and_then(Kind::from_word)
            .ok_or_else(own_fault)?;
        let mut schema = Schema {
            kind,
            ..Schema::default()
        };
        for (keyword, value) in entries {
            let fault = || format!("{path}.{keyword}");
            let size = || match value {
                Value::Int(0..) => Ok(Some(value.clone())),
                _ => Err(fault()),
            };
            match (keyword.as_str(), kind) {
                ("type", _) => {}
                ("description", _) => drop(value.as_text().ok_or_else(fault)?),
                ("default", _) => schema.default = Some(value.clone()),
                ("enum", _) => {
                    schema.choices = Some(value.as_list().ok_or_else(fault)?.to_vec());
                }
                ("minimum" | "maximum", Kind::Integer | Kind::Number) => {
                    if !matches!(value, Value::Int(_) | Value::Float(_)) {
                        return Err(fault());
                    }
                    if keyword == "minimum" {
                        schema.least = Some(value.clone());
                    } else {
                        schema.most = Some(value.clone());
                    }
                }
                ("minLength", Kind::String) | ("minItems", Kind::Array) => schema.least = size()?,
                ("maxLength", Kind::String) | ("maxItems", Kind::Array) => schema.most = size()?,
                ("items", Kind::Array) => {
                    let items = Schema::read_at(value, &fault(), depth + 1)?;
                    schema.items = Some(Box::new(items));
                }
                ("properties", Kind::Object) => {
                    for (name, value) in value.as_object().ok_or_else(fault)? {
                        let path = format!("{path}.properties.{name}");
                        let property = Schema::read_at(value, &path, depth + 1)?;
                        schema.properties.insert(name.clone(), property);
                    }
                }
                ("required", Kind::Object) => {
                    for name in value.as_list().ok_or_else(fault)? {
                        let name = name.as_text().ok_or_else(fault)?;
                        schema.required.push(name.to_string());
                    }
                }
                ("additionalProperties", Kind::Object) => {
                    schema.closed = !value.as_bool().ok_or_else(fault)?;
                }
                _ => return Err(fault()),
            }
        }
        Ok(schema)
    }

    /// The value with its defaults, or the first problem.
    pub fn check(&self, value: Value) -> Result<Value, String> {
        self.check_at(value, "$")
    }

    fn check_at(&self, value: Value, path: &str) -> Result<Value, String> {
        let problem = |text: String| Err(format!("{path}: {text}"));
        if !self.kind.fits(&value) {
            return problem(format!("expected {}", self.kind.word()));
        }
        if self.choices.as_ref().is_some_and(|c| !c.contains(&value)) {
            return problem("not a choice".to_string());
        }
        let (measure, below, above, unit) = match (self.kind, &value) {
            (Kind::String, Value::Text(text)) => {
                (Value::size(text.chars().count()), "shorter", "longer", "")
            }
            (Kind::Array, Value::List(items)) => {
                (Value::size(items.len()), "fewer", "more", " items")
            }
            (_, number @ (Value::Int(_) | Value::Float(_))) => (number.clone(), "less", "more", ""),
            _ => (Value::Null, "", "", ""),
        };
        if let Some(least) = &self.least {
            if measure.compare(least) == Some(Ordering::Less) {
                return problem(format!("{below} than {}{unit}", least.canonical()));
            }
        }
        if let Some(most) = &self.most {
            if measure.compare(most) == Some(Ordering::Greater) {
                return problem(format!("{above} than {}{unit}", most.canonical()));
            }
        }
        match (self.kind, value) {
            (Kind::Array, Value::List(values)) => {
                let Some(items) = &self.items else {
                    return Ok(Value::List(values));
                };
                let checked: Result<Vec<Value>, String> = values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| items.check_at(value, &format!("{path}[{index}]")))
                    .collect();
                checked.map(Value::List)
            }
            (Kind::Object, Value::Object(entries)) => {
                self.check_entries(entries, path).map(Value::Object)
            }
            (_, value) => Ok(value),
        }
    }

    fn check_entries(&self, entries: Object, path: &str) -> Result<Object, String> {
        for name in &self.required {
            if !entries.contains_key(name) {
                return Err(format!("{path}.{name}: missing"));
            }
        }
        let mut checked = Object::new();
        for (name, value) in entries {
            let value = match self.properties.get(&name) {
                Some(property) => property.check_at(value, &format!("{path}.{name}"))?,
                None if self.closed => return Err(format!("{path}.{name}: unknown")),
                None => value,
            };
            checked.insert(name, value);
        }
        for (name, property) in &self.properties {
            if let Some(default) = &property.default {
                if !checked.contains_key(name) {
                    checked.insert(name.clone(), default.clone());
                }
            }
        }
        Ok(checked)
    }
}
