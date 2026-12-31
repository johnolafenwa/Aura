//! Pulls tool calls out of the text a language model streams, as an agent runtime does.
//!
//! The stream is followed with one number: how much of the next tag has been seen. A call is
//! read in one pass that repairs as it goes, and keeps places in the body instead of values.
//! A body that needed no repair is what a strict parser would accept.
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

/// A value in the body of a call. Text and numbers are ranges of bytes.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    Text(usize, usize),
    Integer(usize, usize),
    Number(usize, usize),
    Flag(bool),
    Null,
    /// A list, as a range of the reader's items.
    List(usize, usize),
    Object,
}

/// Reads one call. Where a model slipped, it goes on as if the text were right.
struct Reader<'a> {
    body: &'a [u8],
    at: usize,
    repaired: bool,
    /// Members as depth, key and value.
    members: &'a mut Vec<(usize, (usize, usize), Value)>,
    items: &'a mut Vec<Value>,
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<u8> {
        while let Some(b' ' | b'\n') = self.body.get(self.at) {
            self.at += 1;
        }
        self.body.get(self.at).copied()
    }

    fn text(&mut self) -> Option<(usize, usize)> {
        if self.peek()? != b'"' {
            return None;
        }
        let start = self.at + 1;
        let mut at = start;
        loop {
            match self.body.get(at) {
                Some(b'"') => {
                    self.at = at + 1;
                    return Some((start, at));
                }
                Some(b'\\') => at += 2,
                Some(_) => at += 1,
                None if at > self.body.len() => return None,
                None => {
                    self.repaired = true;
                    self.at = at;
                    return Some((start, at));
                }
            }
        }
    }

    /// After an item: whether another one follows. Also takes the closing bracket.
    fn more(&mut self, closing: u8) -> Option<bool> {
        let Some(mut next) = self.peek() else {
            self.repaired = true;
            return Some(false);
        };
        let comma = next == b',';
        if comma {
            self.at += 1;
            // A comma at the very end is dropped, and so is one before a bracket.
            let Some(after) = self.peek() else {
                self.repaired = true;
                return Some(false);
            };
            next = after;
        }
        if next == closing {
            self.repaired |= comma;
            self.at += 1;
            return Some(false);
        }
        comma.then_some(true)
    }

    fn word(&mut self) -> Option<Value> {
        let rest = &self.body[self.at..];
        let len = (rest.iter().position(|byte| !byte.is_ascii_alphabetic())).unwrap_or(rest.len());
        self.at += len;
        let (value, plain) = match &rest[..len] {
            b"true" => (Value::Flag(true), true),
            b"false" => (Value::Flag(false), true),
            b"null" => (Value::Null, true),
            b"True" => (Value::Flag(true), false),
            b"False" => (Value::Flag(false), false),
            b"None" => (Value::Null, false),
            _ => return None,
        };
        self.repaired |= !plain;
        Some(value)
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.at;
        let digits = |at: usize| {
            let rest = &self.body[at..];
            at + rest
                .iter()
                .position(|byte| !byte.is_ascii_digit())
                .unwrap_or(rest.len())
        };
        let mut end = digits(start);
        if end == start {
            return None;
        }
        let whole = self.body.get(end) != Some(&b'.');
        if !whole {
            let last = digits(end + 1);
            if last == end + 1 {
                return None;
            }
            end = last;
        }
        self.at = end;
        Some(if whole {
            Value::Integer(start, end)
        } else {
            Value::Number(start, end)
        })
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        match self.peek()? {
            b'"' => self.text().map(|(start, end)| Value::Text(start, end)),
            b'{' => self.object(depth + 1),
            b'[' => {
                self.at += 1;
                let mut own = [Value::Null; 16];
                let mut len = 0;
                let first = self.peek();
                if first == Some(b']') {
                    self.at += 1;
                } else if first.is_none() {
                    self.repaired = true;
                } else {
                    loop {
                        *own.get_mut(len)? = self.value(depth)?;
                        len += 1;
                        if !self.more(b']')? {
                            break;
                        }
                    }
                }
                let start = self.items.len();
                self.items.extend_from_slice(&own[..len]);
                Some(Value::List(start, start + len))
            }
            b'0'..=b'9' => self.number(),
            _ => self.word(),
        }
    }

    fn object(&mut self, depth: usize) -> Option<Value> {
        self.at += 1;
        match self.peek() {
            Some(b'}') => {
                self.at += 1;
                return Some(Value::Object);
            }
            None => {
                self.repaired = true;
                return Some(Value::Object);
            }
            _ => {}
        }
        loop {
            let key = self.text()?;
            if self.peek()? != b':' {
                return None;
            }
            self.at += 1;
            let value = self.value(depth)?;
            self.members.push((depth, key, value));
            if !self.more(b'}')? {
                return Some(Value::Object);
            }
        }
    }
}

struct Runtime<'a> {
    tools: &'a [Tool],
    /// Every call, one after the other.
    calls: String,
    count: usize,
    repaired: usize,
    problems: BTreeMap<&'static str, usize>,
    members: Vec<(usize, (usize, usize), Value)>,
    items: Vec<Value>,
}

fn push_text(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(at) = memchr::memchr(b'\\', rest.as_bytes()) {
        out.push_str(&rest[..at]);
        // The input has no other escapes than these.
        out.push(match rest.as_bytes()[at + 1] {
            b'n' => '\n',
            other => other as char,
        });
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
}

impl Runtime<'_> {
    fn accept(&mut self, body: &str) {
        let start = self.calls.len();
        if let Err(name) = self.read_call(body) {
            self.calls.truncate(start);
            *self.problems.entry(name).or_insert(0) += 1;
        } else {
            self.count += 1;
        }
    }

    fn read_call(&mut self, body: &str) -> Result<(), &'static str> {
        self.members.clear();
        self.items.clear();
        let mut reader = Reader {
            body: body.as_bytes(),
            at: 0,
            repaired: false,
            members: &mut self.members,
            items: &mut self.items,
        };
        if reader.peek() != Some(b'{') || reader.object(1).is_none() || reader.peek().is_some() {
            return Err("malformed");
        }
        self.repaired += reader.repaired as usize;
        let (mut name, mut has_arguments) = (None, false);
        for &(_, (from, to), value) in self.members.iter().filter(|member| member.0 == 1) {
            match (&body[from..to], value) {
                ("name", Value::Text(from, to)) => name = Some(&body[from..to]),
                ("arguments", Value::Object) => has_arguments = true,
                _ => {}
            }
        }
        let name = name.filter(|_| has_arguments).ok_or("malformed")?;
        let tool = (self.tools.iter())
            .find(|tool| tool.name == name)
            .ok_or("unknown_tool")?;
        let out = &mut self.calls;
        out.push_str(tool.name);
        out.push('(');
        let given = self.members.iter().filter(|member| member.0 == 2);
        let mut used = 0;
        for parameter in &tool.parameters {
            let found =
                (given.clone()).find(|(_, (from, to), _)| &body[*from..*to] == parameter.name);
            let Some(&(_, _, value)) = found else {
                if parameter.required {
                    return Err("missing_argument");
                }
                continue;
            };
            if used > 0 {
                out.push_str(", ");
            }
            used += 1;
            out.push_str(parameter.name);
            out.push('=');
            match (value, parameter.kind) {
                (Value::Text(from, to), "string") => push_text(&body[from..to], out),
                (Value::Text(from, to), "integer") => {
                    let number: i64 = body[from..to].parse().map_err(|_| "wrong_type")?;
                    out.push_str(itoa::Buffer::new().format(number));
                }
                (Value::Integer(from, to), "integer" | "number")
                | (Value::Number(from, to), "number") => out.push_str(&body[from..to]),
                (Value::Flag(flag), "boolean") => out.push_str(if flag { "yes" } else { "no" }),
                (Value::List(from, to), "array") => {
                    out.push('[');
                    for (i, item) in self.items[from..to].iter().enumerate() {
                        let Value::Text(from, to) = *item else {
                            return Err("wrong_type");
                        };
                        if i > 0 {
                            out.push(';');
                        }
                        push_text(&body[from..to], out);
                    }
                    out.push(']');
                }
                _ => return Err("wrong_type"),
            }
        }
        if used < given.count() {
            return Err("unknown_argument");
        }
        out.push(')');
        Ok(())
    }
}

/// Follows one response as it arrives.
#[derive(Default)]
struct StreamParser {
    body: String,
    in_call: bool,
    /// How many letters of the next tag have been seen.
    seen: usize,
}

impl StreamParser {
    /// Takes the next chunk and adds the text that is safe to show to `shown`.
    fn feed(&mut self, chunk: &str, shown: &mut String, runtime: &mut Runtime) {
        let mut rest = chunk;
        while !rest.is_empty() {
            let tag = if self.in_call { CLOSING } else { OPENING };
            let out = if self.in_call {
                &mut self.body
            } else {
                &mut *shown
            };
            if self.seen == 0 {
                // Both tags have their only "<" at the start.
                let Some(at) = memchr::memchr(b'<', rest.as_bytes()) else {
                    out.push_str(rest);
                    return;
                };
                out.push_str(&rest[..at]);
                rest = &rest[at + 1..];
                self.seen = 1;
                continue;
            }
            let same = (rest.bytes().zip(tag.bytes().skip(self.seen)))
                .take_while(|(a, b)| a == b)
                .count();
            self.seen += same;
            rest = &rest[same..];
            if self.seen == tag.len() {
                if self.in_call {
                    runtime.accept(&self.body);
                    self.body.clear();
                }
                self.in_call = !self.in_call;
                self.seen = 0;
            } else if !rest.is_empty() {
                out.push_str(&tag[..self.seen]);
                self.seen = 0;
            }
        }
    }

    /// Handles what is left when the response ends.
    fn finish(&mut self, runtime: &mut Runtime) -> &'static str {
        let (seen, in_call) = (self.seen, self.in_call);
        (self.seen, self.in_call) = (0, false);
        if in_call {
            self.body.push_str(&CLOSING[..seen]);
            runtime.accept(&self.body);
            self.body.clear();
            return "";
        }
        &OPENING[..seen]
    }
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
        calls: String::new(),
        repaired: 0,
        problems: BTreeMap::new(),
        count: 0,
        members: Vec::new(),
        items: Vec::new(),
    };
    let (mut chunks, mut shown, mut size, mut checksum) = (0, 0, 0, 0);
    let mut parser = StreamParser::default();
    let mut text = String::new();
    for response in &responses {
        for chunk in response {
            text.clear();
            parser.feed(chunk, &mut text, &mut runtime);
            chunks += 1;
            if !text.is_empty() {
                shown += 1;
                size += text.len();
                checksum = add_text(checksum, &text);
            }
        }
        checksum = add_text(checksum, parser.finish(&mut runtime));
    }
    checksum = add_text(checksum, &runtime.calls);
    let problems: Vec<String> = (runtime.problems.iter())
        .map(|(name, times)| format!("{name}:{times}"))
        .collect();
    println!(
        "tool_call_parser responses={count} chunks={chunks} shown={shown} bytes={size} calls={} repaired={} problems={} checksum={checksum}",
        runtime.count,
        runtime.repaired,
        problems.join(",")
    );
}
