//! Checks many JSON requests against a JSON Schema and lists what is wrong with each.
//!
//! The schema is read from JSON as well. Reading the requests and checking them is
//! timed as work.
use regex::Regex;
use serde_json::Value;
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

/// One schema with its keywords. Schemas inside it are named by their place in the list.
#[derive(Default)]
struct Schema {
    types: Vec<String>,
    allowed: Vec<Value>,
    properties: HashMap<String, usize>,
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

fn as_strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(as_strings).collect(),
        _ => Vec::new(),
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
                "type" => schema.types = as_strings(argument),
                "required" => schema.required = as_strings(argument),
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
                "enum" => schema.allowed = list.to_vec(),
                "anyOf" => schema.any_of = list.iter().map(|item| self.compile(item)).collect(),
                "properties" => {
                    for (name, field) in argument.as_object().unwrap() {
                        let place = self.compile(field);
                        schema.properties.insert(name.clone(), place);
                    }
                }
                _ => {}
            }
        }
        self.schemas.push(schema);
        self.schemas.len() - 1
    }

    /// Adds "path keyword" to `errors` for every rule the value breaks.
    fn check(&self, place: usize, value: &Value, path: &str, errors: &mut Vec<String>) {
        let schema = &self.schemas[place];
        let mut fail = |failed: bool, keyword: &str| {
            if failed {
                errors.push(format!("{path} {keyword}"));
            }
        };
        fail(
            !schema.types.is_empty() && !has_type(value, &schema.types),
            "type",
        );
        fail(
            !schema.allowed.is_empty() && !schema.allowed.contains(value),
            "enum",
        );
        if !schema.any_of.is_empty() {
            let fits = schema.any_of.iter().any(|choice| {
                let mut problems = Vec::new();
                self.check(*choice, value, path, &mut problems);
                problems.is_empty()
            });
            fail(!fits, "anyOf");
        }
        match value {
            Value::String(text) => {
                let length = text.chars().count();
                fail(
                    schema.min_length.is_some_and(|limit| length < limit),
                    "minLength",
                );
                fail(
                    schema.max_length.is_some_and(|limit| length > limit),
                    "maxLength",
                );
                let pattern = schema.pattern.as_ref();
                fail(
                    pattern.is_some_and(|pattern| !pattern.is_match(text)),
                    "pattern",
                );
            }
            Value::Array(items) => {
                fail(
                    schema.min_items.is_some_and(|limit| items.len() < limit),
                    "minItems",
                );
                fail(
                    schema.max_items.is_some_and(|limit| items.len() > limit),
                    "maxItems",
                );
                fail(schema.unique_items && has_repeats(items), "uniqueItems");
                if let Some(place) = schema.items {
                    for (i, item) in items.iter().enumerate() {
                        self.check(place, item, &format!("{path}/{i}"), errors);
                    }
                }
            }
            Value::Object(fields) => {
                for name in &schema.required {
                    fail(!fields.contains_key(name), "required");
                }
                let unknown = fields
                    .keys()
                    .any(|name| !schema.properties.contains_key(name));
                fail(unknown && schema.closed, "additionalProperties");
                for (name, field) in fields {
                    if let Some(property) = schema.properties.get(name) {
                        self.check(*property, field, &format!("{path}/{name}"), errors);
                    }
                }
            }
            Value::Number(number) => {
                let number = number.as_f64().unwrap_or(0.0);
                fail(
                    schema.minimum.is_some_and(|limit| number < limit),
                    "minimum",
                );
                fail(
                    schema.maximum.is_some_and(|limit| number > limit),
                    "maximum",
                );
            }
            _ => {}
        }
    }
}

fn has_type(value: &Value, types: &[String]) -> bool {
    types.iter().any(|name| match name.as_str() {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    })
}

fn has_repeats(items: &[Value]) -> bool {
    (items.iter().enumerate()).any(|(i, item)| items[..i].contains(item))
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 379 };
    let requests: Vec<String> = (0..count).map(|_| make_request(&mut rng)).collect();
    let started = Instant::now();
    let validator = Validator::new(&serde_json::from_str(SCHEMA).unwrap());
    let results: Vec<Vec<String>> = (requests.iter())
        .map(|request| {
            let mut errors = Vec::new();
            match serde_json::from_str(request) {
                Ok(value) => validator.check(validator.schemas.len() - 1, &value, "", &mut errors),
                Err(_) => errors.push(" syntax".to_string()),
            }
            errors.sort();
            errors
        })
        .collect();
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
