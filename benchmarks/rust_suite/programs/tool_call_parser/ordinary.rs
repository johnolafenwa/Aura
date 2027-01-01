//! Pulls tool calls out of the text a language model streams, as an agent runtime does.
//!
//! Text outside <tool_call> tags goes to the user as it arrives. The JSON inside is
//! repaired where models often slip, then its arguments are checked against the
//! tool's parameters and turned into a call.
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const WORDS: [&str; 16] = [
    "let",
    "me",
    "check",
    "the",
    "weather",
    "for",
    "you",
    "a < b",
    "first",
    "then",
    "<b>now</b>",
    "search",
    "files",
    "<tool",
    "and",
    "done",
];
const OPENING: &str = "<tool_call>";
const CLOSING: &str = "</tool_call>";

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Parameter {
    name: &'static str,
    kind: &'static str,
    required: bool,
}

struct Tool {
    name: &'static str,
    parameters: Vec<Parameter>,
}

fn make_tools() -> Vec<Tool> {
    let tool = |name, parameters: &[(&'static str, &'static str, bool)]| Tool {
        name,
        parameters: (parameters.iter())
            .map(|&(name, kind, required)| Parameter {
                name,
                kind,
                required,
            })
            .collect(),
    };
    vec![
        tool(
            "get_weather",
            &[("city", "string", true), ("days", "integer", false)],
        ),
        tool(
            "search_files",
            &[
                ("query", "string", true),
                ("folders", "array", true),
                ("hidden", "boolean", false),
            ],
        ),
        tool(
            "set_alarm",
            &[
                ("hour", "integer", true),
                ("minute", "integer", true),
                ("label", "string", false),
                ("repeat", "boolean", false),
            ],
        ),
        tool(
            "convert",
            &[("amount", "number", true), ("unit", "string", true)],
        ),
    ]
}

fn make_text(count: usize, rng: &mut Rng) -> String {
    let words: Vec<&str> = (0..count).map(|_| WORDS[rng.next() % 16]).collect();
    words.join(" ")
}

fn make_value(kind: &str, rng: &mut Rng) -> String {
    match kind {
        "integer" => {
            // Models sometimes write a number as text.
            let number = rng.next() % 60;
            if rng.next().is_multiple_of(8) {
                format!("\"{number}\"")
            } else {
                number.to_string()
            }
        }
        "number" => format!("{}.25", rng.next() % 500),
        "boolean" => ["true", "false", "True", "False"][rng.next() % 4].to_string(),
        "array" => {
            let items: Vec<String> = (0..rng.next() % 4)
                .map(|_| format!("\"{}\"", make_text(1, rng)))
                .collect();
            format!("[{}]", items.join(", "))
        }
        _ => {
            let text = make_text(1 + rng.next() % 6, rng);
            let end = ["", "\\n", " \\\"now\\\"", "}"][rng.next() % 4];
            format!("\"{text}{end}\"")
        }
    }
}

/// About half of the calls have a mistake in them.
fn make_call(tools: &[Tool], rng: &mut Rng) -> String {
    let tool = &tools[rng.next() % tools.len()];
    let mistake = rng.next() % 20;
    let mut arguments = Vec::new();
    for (i, parameter) in tool.parameters.iter().enumerate() {
        let wanted = parameter.required || rng.next().is_multiple_of(2);
        if wanted && !(mistake == 0 && i == 0) {
            let kind = if mistake == 1 && i == 0 {
                "array"
            } else {
                parameter.kind
            };
            arguments.push(format!("\"{}\": {}", parameter.name, make_value(kind, rng)));
        }
    }
    if mistake == 2 {
        arguments.push("\"extra\": null".to_string());
    }
    let name = if mistake == 3 {
        "make_coffee"
    } else {
        tool.name
    };
    let inner = arguments.join(", ");
    match mistake {
        4 => format!("{{\"name\": \"{name}\", \"arguments\": {{{inner},}}}}"),
        5 => format!("{{\"name\": \"{name}\", \"arguments\": {{{inner}}}"),
        6 => format!("{{\"name\": \"{name}\" \"arguments\": {{{inner}}}}}"),
        7 => format!("{{\"tool\": \"{name}\"}}"),
        _ => format!("{{\"name\": \"{name}\", \"arguments\": {{{inner}}}}}"),
    }
}

fn make_response(tools: &[Tool], rng: &mut Rng) -> Vec<String> {
    let mut text = make_text(5 + rng.next() % 30, rng);
    for _ in 0..rng.next() % 4 {
        text += &format!("\n{OPENING}\n{}\n{CLOSING}\n", make_call(tools, rng));
        text += &make_text(rng.next() % 10, rng);
    }
    if rng.next().is_multiple_of(10) {
        // The model ran out of tokens in the middle of a call.
        let call = make_call(tools, rng);
        text += OPENING;
        text += &call[..call.len() - rng.next() % 20];
    }
    let mut chunks = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = text.len().min(at + 1 + rng.next() % 10);
        chunks.push(text[at..end].to_string());
        at = end;
    }
    chunks
}

/// Fixes the mistakes that models make most: commas before a closing bracket, Python's
/// words for true, false and null, and brackets that are never closed.
fn repair(text: &str) -> String {
    let mut out = String::new();
    let mut open = Vec::new();
    let (mut in_string, mut escaped, mut comma) = (false, false, false);
    let mut word = String::new();
    for letter in text.chars() {
        if in_string {
            out.push(letter);
            if escaped {
                escaped = false;
            } else if letter == '\\' {
                escaped = true;
            } else if letter == '"' {
                in_string = false;
            }
            continue;
        }
        if ('A'..='z').contains(&letter) && letter != '[' && letter != ']' {
            word.push(letter);
            continue;
        }
        out += plain_word(&word);
        word.clear();
        match letter {
            ',' => {
                comma = true;
                continue;
            }
            ' ' | '\n' => continue,
            '}' | ']' => {
                comma = false;
                open.pop();
            }
            '{' => open.push('}'),
            '[' => open.push(']'),
            '"' => in_string = true,
            _ => {}
        }
        if comma {
            out.push(',');
            comma = false;
        }
        out.push(letter);
    }
    if in_string {
        out.push('"');
    }
    out += plain_word(&word);
    out.extend(open.iter().rev());
    out
}

fn plain_word(word: &str) -> &str {
    match word {
        "True" => "true",
        "False" => "false",
        "None" => "null",
        _ => word,
    }
}

/// The value as text for the call, or None if it is of another kind.
fn convert(value: &Value, kind: &str) -> Option<String> {
    match (value, kind) {
        (Value::String(text), "string") => Some(text.clone()),
        (Value::String(text), "integer") => Some(text.parse::<i64>().ok()?.to_string()),
        (Value::Number(number), "integer") => Some(number.as_i64()?.to_string()),
        (Value::Number(number), "number") => Some(number.to_string()),
        (Value::Bool(flag), "boolean") => Some(if *flag { "yes" } else { "no" }.to_string()),
        (Value::Array(items), "array") => {
            let texts: Option<Vec<String>> =
                items.iter().map(|item| convert(item, "string")).collect();
            Some(format!("[{}]", texts?.join(";")))
        }
        _ => None,
    }
}

struct Runtime<'a> {
    tools: &'a [Tool],
    calls: Vec<String>,
    repaired: usize,
    problems: BTreeMap<&'static str, usize>,
}

impl Runtime<'_> {
    fn accept(&mut self, body: &str) {
        let mut parsed: Result<Value, _> = serde_json::from_str(body);
        if parsed.is_err() {
            parsed = serde_json::from_str(&repair(body));
            if parsed.is_ok() {
                self.repaired += 1;
            }
        }
        let call = match &parsed {
            Ok(Value::Object(fields)) => self.read_call(fields),
            _ => Err("malformed"),
        };
        match call {
            Ok(call) => self.calls.push(call),
            Err(name) => *self.problems.entry(name).or_insert(0) += 1,
        }
    }

    /// Checks a call and writes it as name(parameter=value, ...).
    fn read_call(&self, fields: &Map<String, Value>) -> Result<String, &'static str> {
        let (Some(Value::String(name)), Some(Value::Object(arguments))) =
            (fields.get("name"), fields.get("arguments"))
        else {
            return Err("malformed");
        };
        let tool = (self.tools.iter())
            .find(|tool| tool.name == name)
            .ok_or("unknown_tool")?;
        let mut parts = Vec::new();
        for parameter in &tool.parameters {
            if let Some(value) = arguments.get(parameter.name) {
                let text = convert(value, parameter.kind).ok_or("wrong_type")?;
                parts.push(format!("{}={text}", parameter.name));
            } else if parameter.required {
                return Err("missing_argument");
            }
        }
        if parts.len() < arguments.len() {
            return Err("unknown_argument");
        }
        Ok(format!("{}({})", tool.name, parts.join(", ")))
    }
}

/// Follows one response as it arrives.
#[derive(Default)]
struct StreamParser {
    /// What has arrived but may still be part of a tag, or the body of an open call.
    held: String,
    in_call: bool,
}

impl StreamParser {
    /// Takes the next chunk and returns the text that is safe to show.
    fn feed(&mut self, chunk: &str, runtime: &mut Runtime) -> String {
        self.held += chunk;
        let mut shown = String::new();
        while let Some((before, after)) =
            (self.held).split_once(if self.in_call { CLOSING } else { OPENING })
        {
            if self.in_call {
                runtime.accept(before);
            } else {
                shown += before;
            }
            self.held = after.to_string();
            self.in_call = !self.in_call;
        }
        if !self.in_call {
            let rest = self
                .held
                .split_off(self.held.len() - start_of_tag(&self.held));
            shown += &std::mem::replace(&mut self.held, rest);
        }
        shown
    }

    /// Handles what is left when the response ends.
    fn finish(self, runtime: &mut Runtime) -> String {
        if self.in_call {
            runtime.accept(&self.held);
            return String::new();
        }
        self.held
    }
}

/// How many letters at the end of the text could be the start of a tag.
fn start_of_tag(text: &str) -> usize {
    (1..OPENING.len())
        .rev()
        .find(|length| text.ends_with(&OPENING[..*length]))
        .unwrap_or(0)
}

fn add_text(checksum: u64, text: &str) -> u64 {
    (text.bytes()).fold(checksum, |sum, byte| (sum * 31 + byte as u64) % 1000000007)
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 373 };
    let tools = make_tools();
    let responses: Vec<Vec<String>> = (0..count)
        .map(|_| make_response(&tools, &mut rng))
        .collect();
    let mut runtime = Runtime {
        tools: &tools,
        calls: Vec::new(),
        repaired: 0,
        problems: BTreeMap::new(),
    };
    let (mut chunks, mut shown, mut size, mut checksum) = (0, 0, 0, 0);
    for response in &responses {
        let mut parser = StreamParser::default();
        for chunk in response {
            let text = parser.feed(chunk, &mut runtime);
            chunks += 1;
            if !text.is_empty() {
                shown += 1;
                size += text.len();
                checksum = add_text(checksum, &text);
            }
        }
        checksum = add_text(checksum, &parser.finish(&mut runtime));
    }
    for call in &runtime.calls {
        checksum = add_text(checksum, call);
    }
    let problems: Vec<String> = (runtime.problems.iter())
        .map(|(name, times)| format!("{name}:{times}"))
        .collect();
    println!(
        "tool_call_parser responses={count} chunks={chunks} shown={shown} bytes={size} calls={} repaired={} problems={} checksum={checksum}",
        runtime.calls.len(),
        runtime.repaired,
        problems.join(",")
    );
}
