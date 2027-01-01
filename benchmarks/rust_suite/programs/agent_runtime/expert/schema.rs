//! Schemas of arguments: reading them and checking values.

use crate::value::{Key, Object, Value};
use std::cmp::Ordering;
use std::rc::Rc;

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
    /// In the order of their names.
    properties: Vec<(Rc<str>, Schema)>,
    required: Vec<Rc<str>>,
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
            .and_then(|word| Kind::from_word(word))
            .ok_or_else(own_fault)?;
        let mut schema = Schema {
            kind,
            ..Schema::default()
        };
        for (keyword, value) in &entries.entries {
            let fault = || format!("{path}.{}", &**keyword);
            let size = || match value {
                Value::Int(0..) => Ok(Some(value.clone())),
                _ => Err(fault()),
            };
            match (&**keyword, kind) {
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
                    if &**keyword == "minimum" {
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
                    for (name, value) in &value.as_object().ok_or_else(fault)?.entries {
                        let name = &**name;
                        let path = format!("{path}.properties.{name}");
                        let property = Schema::read_at(value, &path, depth + 1)?;
                        schema.properties.push((Rc::from(name), property));
                    }
                }
                ("required", Kind::Object) => {
                    for name in value.as_list().ok_or_else(fault)? {
                        let name = name.as_text().ok_or_else(fault)?;
                        schema.required.push(Rc::clone(name));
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
    pub fn check(&self, value: &Value) -> Result<Value, String> {
        let fault = match self.check_value(value) {
            Ok(value) => return Ok(value),
            Err(fault) => fault,
        };
        let mut path = "$".to_string();
        for part in fault.path.iter().rev() {
            match part {
                Part::Item(index) => path += &format!("[{index}]"),
                Part::Entry(name) => {
                    path.push('.');
                    path += name;
                }
            }
        }
        Err(format!("{path}: {}", fault.text))
    }

    fn check_value(&self, value: &Value) -> Result<Value, Fault> {
        if !self.kind.fits(value) {
            return Err(Fault::new(format!("expected {}", self.kind.word())));
        }
        if self.choices.as_ref().is_some_and(|c| !c.contains(value)) {
            return Err(Fault::new("not a choice".to_string()));
        }
        if self.least.is_some() || self.most.is_some() {
            self.check_bounds(value)?;
        }
        match (self.kind, value) {
            (Kind::Array, Value::List(list)) => {
                let Some(schema) = &self.items else {
                    return Ok(value.clone());
                };
                let checked: Result<Vec<Value>, Fault> = list
                    .items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let checked = schema.check_value(item);
                        checked.map_err(|fault| fault.inside(Part::Item(index)))
                    })
                    .collect();
                checked.map(Value::list)
            }
            (Kind::Object, Value::Object(object)) => self.check_entries(object),
            _ => Ok(value.clone()),
        }
    }

    fn check_bounds(&self, value: &Value) -> Result<(), Fault> {
        let (measure, below, above, unit) = match value {
            Value::Text(text) => (Value::size(text.chars().count()), "shorter", "longer", ""),
            Value::List(list) => (Value::size(list.items.len()), "fewer", "more", " items"),
            number => (number.clone(), "less", "more", ""),
        };
        if let Some(least) = &self.least {
            if measure.compare(least) == Some(Ordering::Less) {
                let text = format!("{below} than {}{unit}", least.canonical());
                return Err(Fault::new(text));
            }
        }
        if let Some(most) = &self.most {
            if measure.compare(most) == Some(Ordering::Greater) {
                let text = format!("{above} than {}{unit}", most.canonical());
                return Err(Fault::new(text));
            }
        }
        Ok(())
    }

    fn check_entries(&self, object: &Rc<Object>) -> Result<Value, Fault> {
        for name in &self.required {
            if object.find(name).is_err() {
                let entry = Part::Entry(Rc::clone(name));
                return Err(Fault::new("missing".to_string()).inside(entry));
            }
        }
        // The entries and the properties are both in order, so they are gone through together.
        let given = &object.entries;
        let mut checked = Vec::with_capacity(given.len().max(self.properties.len()));
        let mut properties = self.properties.iter().peekable();
        for (key, value) in given {
            let inside = |fault: Fault| fault.inside(Part::Entry(Rc::from(&**key)));
            while let Some((name, property)) = properties.next_if(|(name, _)| **name < **key) {
                property.add_default(name, &mut checked);
            }
            let value = match properties.next_if(|(name, _)| **name == **key) {
                Some((_, property)) => property.check_value(value).map_err(inside)?,
                None if self.closed => return Err(inside(Fault::new("unknown".to_string()))),
                None => value.clone(),
            };
            checked.push((key.clone(), value));
        }
        for (name, property) in properties {
            property.add_default(name, &mut checked);
        }
        Ok(Value::Object(Rc::new(Object::new(checked))))
    }

    fn add_default(&self, name: &Rc<str>, entries: &mut Vec<(Key, Value)>) {
        if let Some(default) = &self.default {
            entries.push((Key::Shared(Rc::clone(name)), default.clone()));
        }
    }
}

/// A step on the way from the whole value to a part that is wrong.
enum Part {
    Item(usize),
    Entry(Rc<str>),
}

/// What is wrong with a value, and the way to it from the inside out.
struct Fault {
    text: String,
    path: Vec<Part>,
}

impl Fault {
    fn new(text: String) -> Fault {
        Fault {
            text,
            path: Vec::new(),
        }
    }

    fn inside(mut self, part: Part) -> Fault {
        self.path.push(part);
        self
    }
}
