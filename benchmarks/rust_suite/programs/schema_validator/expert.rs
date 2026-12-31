//! Checks many JSON requests against a JSON Schema and lists what is wrong with each.
//!
//! Requests are read by simd-json into borrowed values. The schema's names are matched
//! against each object once, and a path is only written down when a rule is broken.
use regex::Regex;
use serde_json::Value;
use simd_json::{BorrowedValue, Buffers, StaticNode};
use std::collections::HashMap;
use std::time::Instant;

const SCHEMA: &str = r##"{
  "type": "object",
  "required": ["id", "model", "messages"],
  "additionalProperties": false,
  "properties": {
    "id": {"type": "string", "pattern": "^[a-z]+-[0-9]{3}$"},
    "model": {"enum": ["small", "medium", "large"]},
    "temperature": {"type": "number", "minimum": 0, "maximum": 2},
    "max_tokens": {"type": ["integer", "null"], "minimum": 1},
    "stop": {
      "type": "array",
      "items": {"type": "string", "minLength": 1},
      "maxItems": 4,
      "uniqueItems": true
    },
    "messages": {"type": "array", "minItems": 1, "items": {"$ref": "#/$defs/message"}}
  },
  "$defs": {
    "message": {
      "type": "object",
      "required": ["role", "content"],
      "properties": {
        "role": {"enum": ["system", "user", "assistant", "tool"]},
        "content": {
          "anyOf": [
            {"type": "string", "maxLength": 80},
            {"type": "array", "items": {"$ref": "#/$defs/part"}}
          ]
        },
        "name": {"type": "string", "maxLength": 12}
      }
    },
    "part": {
      "type": "object",
      "required": ["type"],
      "properties": {
        "type": {"enum": ["text", "image"]},
        "text": {"type": "string"},
        "size": {"type": "integer", "minimum": 0}
      }
    }
  }
}"##;
const WORDS: [&str; 16] = [
    "please", "write", "a", "short", "note", "about", "the", "café", "and", "its", "menu", "for",
    "every", "day", "of", "spring",
];

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// True once in `times`.
    fn rarely(&mut self, times: usize) -> bool {
        self.next().is_multiple_of(times)
    }
}

fn make_text(count: usize, rng: &mut Rng) -> String {
    let words: Vec<&str> = (0..count).map(|_| WORDS[rng.next() % 16]).collect();
    format!("\"{}\"", words.join(" "))
}

fn make_content(rng: &mut Rng) -> String {
    if rng.rarely(40) {
        return "null".to_string();
    }
    if !rng.rarely(4) {
        return make_text(2 + rng.next() % 14, rng);
    }
    let mut parts = Vec::new();
    for _ in 0..rng.next() % 4 {
        let kind = if rng.rarely(30) {
            "video"
        } else if rng.rarely(3) {
            "image"
        } else {
            "text"
        };
        let text = make_text(1 + rng.next() % 8, rng);
        let size = (rng.next() % 1000) as i64 - 20;
        parts.push(format!(
            "{{\"type\": \"{kind}\", \"text\": {text}, \"size\": {size}}}"
        ));
    }
    format!("[{}]", parts.join(", "))
}

fn make_request(rng: &mut Rng) -> String {
    let mut fields = Vec::new();
    if !rng.rarely(30) {
        let word = WORDS[rng.next() % 7];
        let number = 100 + rng.next() % 900;
        let joint = if rng.rarely(20) { '_' } else { '-' };
        fields.push(if rng.rarely(30) {
            format!("\"id\": {number}")
        } else {
            format!("\"id\": \"{word}{joint}{number}\"")
        });
    }
    if !rng.rarely(30) {
        let model = if rng.rarely(8) { rng.next() % 4 } else { 1 };
        let model = ["small", "medium", "large", "huge"][model];
        fields.push(format!("\"model\": \"{model}\""));
    }
    if rng.rarely(2) {
        let whole = rng.next() % 2;
        fields.push(format!("\"temperature\": {}.5", whole + rng.next() % 9 / 8));
    }
    if rng.rarely(2) {
        let limit = rng.next() % 2000;
        fields.push(if limit.is_multiple_of(9) {
            "\"max_tokens\": null".to_string()
        } else {
            format!("\"max_tokens\": {}", limit / 9)
        });
    }
    if rng.rarely(3) {
        let stops: Vec<String> = (0..rng.next() % 6)
            .map(|_| make_text(rng.next() % 9 / 4, rng))
            .collect();
        fields.push(format!("\"stop\": [{}]", stops.join(", ")));
    }
    if rng.rarely(40) {
        fields.push("\"user\": 7".to_string());
    }
    let mut messages = Vec::new();
    let count = if rng.rarely(40) {
        0
    } else {
        1 + rng.next() % 8
    };
    for _ in 0..count {
        let mut message = "{".to_string();
        if !rng.rarely(50) {
            let role = if rng.rarely(9) { rng.next() % 5 } else { 0 };
            let role = ["user", "assistant", "tool", "system", "robot"][role];
            message += &format!("\"role\": \"{role}\", ");
        }
        if rng.rarely(6) {
            message += &format!("\"name\": {}, ", make_text(1 + rng.next() % 2, rng));
        }
        messages.push(format!("{message}\"content\": {}}}", make_content(rng)));
    }
    fields.push(format!("\"messages\": [{}]", messages.join(", ")));
    format!("{{{}}}", fields.join(", "))
}

const NULL: u8 = 1;
const BOOLEAN: u8 = 2;
const INTEGER: u8 = 4;
const NUMBER: u8 = 8;
const STRING: u8 = 16;
const ARRAY: u8 = 32;
const OBJECT: u8 = 64;

/// One schema with its keywords. Schemas inside it are named by their place in the list.
#[derive(Default)]
struct Schema {
    /// The types it takes as bits, or 0 for any.
    types: u8,
    /// All enums in this schema hold text.
    allowed: Vec<String>,
    properties: Vec<(String, usize)>,
    required: Vec<String>,
    closed: bool,
    items: Option<usize>,
    any_of: Vec<usize>,
    min_items: Option<usize>,
    max_items: Option<usize>,
    unique_items: bool,
    min_length: Option<usize>,
    max_length: Option<usize>,
    minimum: Option<f64>,
    maximum: Option<f64>,
    pattern: Option<Regex>,
}

fn type_bits(value: &Value) -> u8 {
    match value {
        Value::Array(names) => names.iter().map(type_bits).fold(0, |bits, bit| bits | bit),
        name => match name.as_str().unwrap() {
            "null" => NULL,
            "boolean" => BOOLEAN,
            "integer" => INTEGER,
            "number" => NUMBER | INTEGER,
            "string" => STRING,
            "array" => ARRAY,
            _ => OBJECT,
        },
    }
}

fn strings(values: &[Value]) -> Vec<String> {
    (values.iter())
        .map(|value| value.as_str().unwrap().to_string())
        .collect()
}

/// The way from the root to a value. Each step points at the one before.
#[derive(Clone, Copy)]
enum Path<'a> {
    Root,
    Name(&'a Path<'a>, &'a str),
    Item(&'a Path<'a>, usize),
}

impl Path<'_> {
    fn write(&self, out: &mut String) {
        match self {
            Path::Root => {}
            Path::Name(before, name) => {
                before.write(out);
                out.push('/');
                out.push_str(name);
            }
            Path::Item(before, i) => {
                before.write(out);
                out.push('/');
                out.push_str(itoa::Buffer::new().format(*i));
            }
        }
    }
}

/// Where errors go: a list to fill, or only whether there was one.
struct Errors {
    list: Vec<String>,
    quiet: bool,
    any: bool,
}

impl Errors {
    fn add(&mut self, path: &Path, keyword: &str) {
        self.any = true;
        if !self.quiet {
            let mut text = String::new();
            path.write(&mut text);
            text.push(' ');
            text.push_str(keyword);
            self.list.push(text);
        }
    }
}

struct Validator {
    schemas: Vec<Schema>,
    /// The places of the schemas under $defs.
    names: HashMap<String, usize>,
}

impl Validator {
    fn new(root: &Value) -> Validator {
        let mut validator = Validator {
            schemas: Vec::new(),
            names: HashMap::new(),
        };
        // A schema comes after the ones it refers to.
        for name in ["part", "message"] {
            let place = validator.compile(&root["$defs"][name]);
            validator.names.insert(name.to_string(), place);
        }
        validator.compile(root);
        validator
    }

    /// Turns a schema into a `Schema` and returns its place.
    fn compile(&mut self, value: &Value) -> usize {
        let mut schema = Schema::default();
        for (keyword, argument) in value.as_object().unwrap() {
            let number = argument.as_f64();
            let list = argument.as_array().map(Vec::as_slice).unwrap_or(&[]);
            match keyword.as_str() {
                "$ref" => {
                    let name = argument.as_str().unwrap().trim_start_matches("#/$defs/");
                    return self.names[name];
                }
                "type" => schema.types = type_bits(argument),
                "required" => schema.required = strings(list),
                "additionalProperties" => schema.closed = *argument == Value::Bool(false),
                "uniqueItems" => schema.unique_items = *argument == Value::Bool(true),
                "items" => schema.items = Some(self.compile(argument)),
                "minItems" => schema.min_items = argument.as_u64().map(|limit| limit as usize),
                "maxItems" => schema.max_items = argument.as_u64().map(|limit| limit as usize),
                "minLength" => schema.min_length = argument.as_u64().map(|limit| limit as usize),
                "maxLength" => schema.max_length = argument.as_u64().map(|limit| limit as usize),
                "minimum" => schema.minimum = number,
                "maximum" => schema.maximum = number,
                "pattern" => schema.pattern = Regex::new(argument.as_str().unwrap()).ok(),
                "enum" => schema.allowed = strings(list),
                "anyOf" => schema.any_of = list.iter().map(|item| self.compile(item)).collect(),
                "properties" => {
                    for (name, field) in argument.as_object().unwrap() {
                        let place = self.compile(field);
                        schema.properties.push((name.clone(), place));
                    }
                }
                _ => {}
            }
        }
        self.schemas.push(schema);
        self.schemas.len() - 1
    }

    fn fits(&self, place: usize, value: &BorrowedValue) -> bool {
        let mut errors = Errors {
            list: Vec::new(),
            quiet: true,
            any: false,
        };
        self.check(place, value, &Path::Root, &mut errors);
        !errors.any
    }

    fn check(&self, place: usize, value: &BorrowedValue, path: &Path, errors: &mut Errors) {
        let schema = &self.schemas[place];
        let bits = match value {
            BorrowedValue::Static(StaticNode::Null) => NULL,
            BorrowedValue::Static(StaticNode::Bool(_)) => BOOLEAN,
            BorrowedValue::Static(StaticNode::F64(number)) if number.fract() != 0.0 => NUMBER,
            BorrowedValue::Static(_) => INTEGER,
            BorrowedValue::String(_) => STRING,
            BorrowedValue::Array(_) => ARRAY,
            BorrowedValue::Object(_) => OBJECT,
        };
        // Every number type has the bit of the types that take it.
        if schema.types != 0 && schema.types & bits == 0 {
            errors.add(path, "type");
        }
        if !schema.allowed.is_empty() {
            let known = match value {
                BorrowedValue::String(text) => schema.allowed.iter().any(|allowed| allowed == text),
                _ => false,
            };
            if !known {
                errors.add(path, "enum");
            }
        }
        if !schema.any_of.is_empty() && !schema.any_of.iter().any(|place| self.fits(*place, value))
        {
            errors.add(path, "anyOf");
        }
        match value {
            BorrowedValue::String(text) => {
                if schema.min_length.is_some() || schema.max_length.is_some() {
                    let length = text.chars().count();
                    if schema.min_length.is_some_and(|limit| length < limit) {
                        errors.add(path, "minLength");
                    }
                    if schema.max_length.is_some_and(|limit| length > limit) {
                        errors.add(path, "maxLength");
                    }
                }
                if schema
                    .pattern
                    .as_ref()
                    .is_some_and(|pattern| !pattern.is_match(text))
                {
                    errors.add(path, "pattern");
                }
            }
            BorrowedValue::Array(items) => {
                if schema.min_items.is_some_and(|limit| items.len() < limit) {
                    errors.add(path, "minItems");
                }
                if schema.max_items.is_some_and(|limit| items.len() > limit) {
                    errors.add(path, "maxItems");
                }
                if schema.unique_items && (1..items.len()).any(|i| items[..i].contains(&items[i])) {
                    errors.add(path, "uniqueItems");
                }
                if let Some(place) = schema.items {
                    for (i, item) in items.iter().enumerate() {
                        self.check(place, item, &Path::Item(path, i), errors);
                    }
                }
            }
            BorrowedValue::Object(fields) => {
                for name in &schema.required {
                    if !fields.contains_key(name.as_str()) {
                        errors.add(path, "required");
                    }
                }
                let mut unknown = false;
                for (name, field) in fields.iter() {
                    match schema.properties.iter().find(|(known, _)| known == name) {
                        Some((_, place)) => {
                            self.check(*place, field, &Path::Name(path, name), errors)
                        }
                        None => unknown = true,
                    }
                }
                if unknown && schema.closed {
                    errors.add(path, "additionalProperties");
                }
            }
            BorrowedValue::Static(node) => {
                let number = match node {
                    StaticNode::I64(number) => *number as f64,
                    StaticNode::U64(number) => *number as f64,
                    StaticNode::F64(number) => *number,
                    _ => return,
                };
                if schema.minimum.is_some_and(|limit| number < limit) {
                    errors.add(path, "minimum");
                }
                if schema.maximum.is_some_and(|limit| number > limit) {
                    errors.add(path, "maximum");
                }
            }
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 379 };
    let requests: Vec<String> = (0..count).map(|_| make_request(&mut rng)).collect();
    let started = Instant::now();
    let validator = Validator::new(&serde_json::from_str(SCHEMA).unwrap());
    let mut buffers = Buffers::default();
    let mut text = Vec::new();
    let mut results: Vec<Vec<String>> = Vec::with_capacity(count);
    for request in &requests {
        text.clear();
        text.extend_from_slice(request.as_bytes());
        let mut errors = Errors {
            list: Vec::new(),
            quiet: false,
            any: false,
        };
        match simd_json::to_borrowed_value_with_buffers(&mut text, &mut buffers) {
            Ok(value) => {
                let root = validator.schemas.len() - 1;
                validator.check(root, &value, &Path::Root, &mut errors);
            }
            Err(_) => errors.add(&Path::Root, "syntax"),
        }
        errors.list.sort_unstable();
        results.push(errors.list);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: usize = requests.iter().map(String::len).sum();
    let valid = results.iter().filter(|errors| errors.is_empty()).count();
    let errors: usize = results.iter().map(Vec::len).sum();
    let mut checksum = 0;
    for result in &results {
        for byte in result.iter().flat_map(|error| error.bytes()) {
            checksum = (checksum * 31 + byte as usize) % 1000000007;
        }
        checksum = (checksum * 31 + result.len()) % 1000000007;
    }
    println!(
        "schema_validator requests={count} bytes={size} valid={valid} errors={errors} checksum={checksum}"
    );
}
