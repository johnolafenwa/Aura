//! Handles the text side of a chat completions server: reads each request, says
//! exactly what is wrong with a bad one, and writes the answer to a good one as a
//! stream of events or as one object.
//!
//! The model behind it only repeats the last message, word by word.
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Written as they appear inside a JSON string.
const WORDS: [&str; 16] = [
    "the",
    "server",
    "returns",
    "tokens",
    "model",
    r#"\"fast\""#,
    r"na\u00efve",
    "batch",
    "cache",
    r"C:\\tmp",
    "café",
    "prompt",
    "answer",
    "stop",
    "long",
    "short",
];
const ROLES: [&str; 4] = ["system", "user", "assistant", "tool"];
const MODELS: [&str; 3] = ["small-1", "small-2", "large-1"];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn words(&mut self, least: usize) -> String {
        let count = least + self.next() % 25;
        let words: Vec<&str> = (0..count).map(|_| WORDS[self.next() % 16]).collect();
        words.join(" ")
    }

    fn message(&mut self, fault: Option<usize>) -> String {
        let role = if fault == Some(3) {
            "robot"
        } else {
            ROLES[self.next() % 4]
        };
        if fault == Some(4) {
            return format!(r#"{{"role": "{role}"}}"#);
        }
        let text = self.words(3);
        if self.next().is_multiple_of(4) {
            let more = self.words(1);
            return format!(
                r#"{{"role": "{role}", "content": [{{"type": "text", "text": "{text}"}}, {{"type": "text", "text": "{more}"}}]}}"#
            );
        }
        format!(r#"{{"role": "{role}", "content": "{text}"}}"#)
    }

    /// One request in six has a mistake.
    fn request(&mut self) -> String {
        let fault = self.next() % 48;
        let mut parts = Vec::new();
        if fault != 0 {
            parts.push(format!(r#""model": "{}""#, MODELS[self.next() % 3]));
        }
        if fault != 5 {
            let count = 1 + self.next() % 6;
            let bad = self.next() % count;
            let messages: Vec<String> = (0..count)
                .map(|at| self.message((at == bad).then_some(fault)))
                .collect();
            parts.push(format!(r#""messages": [{}]"#, messages.join(", ")));
        }
        if fault == 1 {
            parts.push(r#""temperature": "hot""#.to_string());
        } else if fault == 2 {
            parts.push(r#""temperature": 2.5"#.to_string());
        } else if !self.next().is_multiple_of(3) {
            parts.push(format!(r#""temperature": 0.{}"#, self.next() % 10));
        }
        if fault == 6 {
            parts.push(r#""max_tokens": 0"#.to_string());
        } else if self.next().is_multiple_of(3) {
            parts.push(format!(r#""max_tokens": {}"#, 1 + self.next() % 30));
        }
        if fault == 7 {
            parts.push(r#""colour": true"#.to_string());
        }
        if !self.next().is_multiple_of(4) {
            parts.push(r#""stream": true"#.to_string());
        }
        if self.next().is_multiple_of(5) {
            parts.push(r#""stop": ["stop", "halt"]"#.to_string());
        }
        let end = if fault == 8 { "" } else { "}" };
        format!("{{{}{end}", parts.join(", "))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    #[serde(rename = "type")]
    _type: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    role: String,
    content: Content,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    model: String,
    messages: Vec<Message>,
    temperature: Option<f64>,
    max_tokens: Option<i64>,
    #[serde(default)]
    stream: bool,
    stop: Option<Vec<String>>,
}

#[derive(Serialize)]
struct Delta {
    content: Option<String>,
}

#[derive(Serialize)]
struct ChunkChoice {
    delta: Delta,
    finish_reason: Option<String>,
    index: i64,
}

#[derive(Serialize)]
struct Chunk {
    choices: Vec<ChunkChoice>,
    created: usize,
    id: String,
    model: String,
    object: String,
}

#[derive(Serialize)]
struct Answer {
    content: String,
    role: String,
}

#[derive(Serialize)]
struct Choice {
    finish_reason: String,
    index: i64,
    message: Answer,
}

#[derive(Serialize)]
struct Usage {
    completion_tokens: usize,
    prompt_tokens: usize,
    total_tokens: usize,
}

#[derive(Serialize)]
struct Completion {
    choices: Vec<Choice>,
    created: usize,
    id: String,
    model: String,
    object: String,
    usage: Usage,
}

#[derive(Serialize)]
struct Problem {
    code: String,
    param: String,
}

impl Problem {
    fn new(code: &str, param: impl Into<String>) -> Problem {
        Problem {
            code: code.to_string(),
            param: param.into(),
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: Problem,
}

fn parse(line: &str) -> Result<Request, Problem> {
    let mut reader = serde_json::Deserializer::from_str(line);
    let request: Request =
        serde_path_to_error::deserialize(&mut reader).map_err(|error| explain(&error))?;
    find_problem(&request).map_or(Ok(request), Err)
}

/// Says what is wrong with a request that does not fit the structs.
fn explain(error: &serde_path_to_error::Error<serde_json::Error>) -> Problem {
    if !error.inner().is_data() {
        return Problem::new("invalid_json", "");
    }
    let message = error.inner().to_string();
    let path = error.path().to_string();
    let path = if path == "." { "" } else { &path };
    let name = message.split('`').nth(1).unwrap_or_default();
    if message.starts_with("missing field") {
        Problem::new("missing", join_path(path, name))
    } else if message.starts_with("unknown field") {
        // The path already ends with the name of the field.
        Problem::new("unknown_field", path)
    } else {
        Problem::new("wrong_type", path)
    }
}

fn join_path(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

/// Checks the values that have the right type.
fn find_problem(request: &Request) -> Option<Problem> {
    for (i, message) in request.messages.iter().enumerate() {
        if !ROLES.contains(&message.role.as_str()) {
            return Some(Problem::new("unknown_value", format!("messages[{i}].role")));
        }
    }
    if request
        .temperature
        .is_some_and(|temperature| !(0.0..=2.0).contains(&temperature))
    {
        return Some(Problem::new("out_of_range", "temperature"));
    }
    if request.max_tokens.is_some_and(|limit| limit < 1) {
        return Some(Problem::new("out_of_range", "max_tokens"));
    }
    None
}

fn text_of(message: &Message) -> String {
    match &message.content {
        Content::Text(text) => text.clone(),
        Content::Parts(parts) => {
            let texts: Vec<&str> = parts.iter().map(|part| part.text.as_str()).collect();
            texts.join(" ")
        }
    }
}

struct Reply {
    pieces: Vec<String>,
    reason: &'static str,
}

/// Repeats the last message up to the limit or a stop word.
fn generate(request: &Request) -> Reply {
    let limit = request.max_tokens.unwrap_or(64) as usize;
    let stops = request.stop.as_deref().unwrap_or_default();
    let mut pieces: Vec<String> = Vec::new();
    let mut reason = "stop";
    for word in text_of(&request.messages[request.messages.len() - 1]).split_whitespace() {
        if stops.iter().any(|stop| stop == word) {
            break;
        }
        if pieces.len() == limit {
            reason = "length";
            break;
        }
        pieces.push(if pieces.is_empty() {
            word.to_string()
        } else {
            format!(" {word}")
        });
    }
    Reply { pieces, reason }
}

fn event(number: usize, model: &str, content: Option<&str>, reason: Option<&str>) -> String {
    let chunk = Chunk {
        choices: vec![ChunkChoice {
            delta: Delta {
                content: content.map(str::to_string),
            },
            finish_reason: reason.map(str::to_string),
            index: 0,
        }],
        created: 1700000000 + number,
        id: format!("chatcmpl-{number:08}"),
        model: model.to_string(),
        object: "chat.completion.chunk".to_string(),
    };
    format!("data: {}\n\n", serde_json::to_string(&chunk).unwrap())
}

#[derive(Default)]
struct Totals {
    valid: usize,
    streamed: usize,
    temperature: f64,
}

/// Adds the parts of the answer to one request to `out`.
fn handle(number: usize, line: &str, totals: &mut Totals, out: &mut Vec<String>) {
    match parse(line) {
        Err(error) => out.push(serde_json::to_string(&ErrorBody { error }).unwrap()),
        Ok(request) => {
            totals.valid += 1;
            totals.temperature += request.temperature.unwrap_or(0.0);
            answer(number, &request, totals, out);
        }
    }
}

fn answer(number: usize, request: &Request, totals: &mut Totals, out: &mut Vec<String>) {
    let reply = generate(request);
    if request.stream {
        totals.streamed += 1;
        for piece in &reply.pieces {
            out.push(event(number, &request.model, Some(piece), None));
        }
        out.push(event(number, &request.model, None, Some(reply.reason)));
        out.push("data: [DONE]\n\n".to_string());
        return;
    }
    let read: usize = request
        .messages
        .iter()
        .map(|message| text_of(message).split_whitespace().count())
        .sum();
    let wrote = reply.pieces.len();
    let completion = Completion {
        choices: vec![Choice {
            finish_reason: reply.reason.to_string(),
            index: 0,
            message: Answer {
                content: reply.pieces.concat(),
                role: "assistant".to_string(),
            },
        }],
        created: 1700000000 + number,
        id: format!("chatcmpl-{number:08}"),
        model: request.model.clone(),
        object: "chat.completion".to_string(),
        usage: Usage {
            completion_tokens: wrote,
            prompt_tokens: read,
            total_tokens: read + wrote,
        },
    };
    out.push(serde_json::to_string(&completion).unwrap());
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6801 };
    let lines: Vec<String> = (0..count).map(|_| rng.request()).collect();
    let mut totals = Totals::default();
    let mut out = Vec::new();
    let started = Instant::now();
    for (number, line) in lines.iter().enumerate() {
        handle(number, line, &mut totals, &mut out);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let bytes: usize = out.iter().map(String::len).sum();
    let checksum = out.iter().fold(0, |checksum, part| {
        let sum: usize = part.bytes().map(usize::from).sum();
        (checksum * 31 + sum) % 1000000007
    });
    println!(
        "completions_api requests={count} valid={} streamed={} parts={} bytes={bytes} temperature={:.1} checksum={checksum}",
        totals.valid,
        totals.streamed,
        out.len(),
        totals.temperature
    );
}
