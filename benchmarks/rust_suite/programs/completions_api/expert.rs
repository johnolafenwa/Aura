//! Handles the text side of a chat completions server: reads each request, says
//! exactly what is wrong with a bad one, and writes the answer to a good one as a
//! stream of events or as one object.
//!
//! Text is borrowed from the request where it can be, all answers go into one buffer,
//! and the parts that all events of an answer share are written once and copied. Only
//! a bad request is read a second time, to find out where the mistake is.
use serde::Deserialize;
use std::borrow::Cow;
use std::io::Write;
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
struct Part<'a> {
    #[serde(rename = "type", borrow)]
    _type: Cow<'a, str>,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

enum Content<'a> {
    Text(Cow<'a, str>),
    Parts(Vec<Part<'a>>),
}

struct ContentVisitor<'a>(std::marker::PhantomData<&'a ()>);

impl<'de: 'a, 'a> serde::de::Visitor<'de> for ContentVisitor<'a> {
    type Value = Content<'a>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("text or a list of parts")
    }

    fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(Content::Text(Cow::Borrowed(text)))
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok(Content::Text(Cow::Owned(text.to_string())))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, parts: A) -> Result<Self::Value, A::Error> {
        Vec::deserialize(serde::de::value::SeqAccessDeserializer::new(parts)).map(Content::Parts)
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Content<'a> {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_any(ContentVisitor(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message<'a> {
    #[serde(borrow)]
    role: Cow<'a, str>,
    #[serde(borrow)]
    content: Content<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    #[serde(borrow)]
    model: Cow<'a, str>,
    #[serde(borrow)]
    messages: Vec<Message<'a>>,
    temperature: Option<f64>,
    max_tokens: Option<i64>,
    #[serde(default)]
    stream: bool,
    #[serde(borrow)]
    stop: Option<Vec<Cow<'a, str>>>,
}

struct Problem {
    code: &'static str,
    param: String,
}

fn explain(line: &str) -> Problem {
    let mut reader = serde_json::Deserializer::from_str(line);
    let result: Result<Request, _> = serde_path_to_error::deserialize(&mut reader);
    let Err(error) = result else {
        unreachable!("the first read failed")
    };
    let mut param = error.path().to_string();
    if param == "." {
        param.clear();
    }
    let message = error.inner().to_string();
    let code = if !error.inner().is_data() {
        param.clear();
        "invalid_json"
    } else if message.starts_with("missing field") {
        if !param.is_empty() {
            param.push('.');
        }
        param += message.split('`').nth(1).unwrap_or_default();
        "missing"
    } else if message.starts_with("unknown field") {
        "unknown_field"
    } else {
        "wrong_type"
    };
    Problem { code, param }
}

fn find_problem(request: &Request) -> Option<Problem> {
    let roles = request.messages.iter();
    if let Some(i) = roles
        .map(|message| &*message.role)
        .position(|role| !ROLES.contains(&role))
    {
        return Some(Problem {
            code: "unknown_value",
            param: format!("messages[{i}].role"),
        });
    }
    let hot = |temperature| !(0.0..=2.0).contains(&temperature);
    let param = if request.temperature.is_some_and(hot) {
        "temperature"
    } else if request.max_tokens.is_some_and(|limit| limit < 1) {
        "max_tokens"
    } else {
        return None;
    };
    Some(Problem {
        code: "out_of_range",
        param: param.to_string(),
    })
}

impl Content<'_> {
    fn words(&self) -> impl Iterator<Item = &str> {
        let (text, parts) = match self {
            Content::Text(text) => (&**text, &[][..]),
            Content::Parts(parts) => ("", &parts[..]),
        };
        let parts = parts.iter().flat_map(|part| part.text.split_whitespace());
        text.split_whitespace().chain(parts)
    }
}

/// Writes text as it appears inside a JSON string.
fn write_escaped(text: &str, out: &mut Vec<u8>) {
    let special = |byte: u8| byte < 32 || byte == b'"' || byte == b'\\';
    if text.bytes().any(special) {
        let start = out.len();
        serde_json::to_writer(&mut *out, text).unwrap();
        out.pop();
        out.remove(start);
    } else {
        out.extend_from_slice(text.as_bytes());
    }
}

#[derive(Default)]
struct Server {
    out: Vec<u8>,
    /// Where each part ends.
    ends: Vec<usize>,
    /// The end of an event with text.
    tail: Vec<u8>,
    valid: usize,
    streamed: usize,
    temperature: f64,
}

impl Server {
    fn handle(&mut self, number: usize, line: &str) {
        let request = match serde_json::from_str::<Request>(line) {
            Ok(request) => request,
            Err(_) => return self.refuse(&explain(line)),
        };
        if let Some(problem) = find_problem(&request) {
            return self.refuse(&problem);
        }
        self.valid += 1;
        self.temperature += request.temperature.unwrap_or(0.0);
        if request.stream {
            self.streamed += 1;
            self.stream(number, &request);
        } else {
            self.complete(number, &request);
        }
    }

    fn refuse(&mut self, problem: &Problem) {
        let Problem { code, param } = problem;
        write!(
            self.out,
            r#"{{"error":{{"code":"{code}","param":"{param}"}}}}"#
        )
        .unwrap();
        self.ends.push(self.out.len());
    }

    fn stream(&mut self, number: usize, request: &Request) {
        self.tail.clear();
        self.tail.extend_from_slice(br#"}],"created":"#);
        write!(self.tail, "{}", 1700000000 + number).unwrap();
        write!(self.tail, r#","id":"chatcmpl-{number:08}","model":""#).unwrap();
        write_escaped(&request.model, &mut self.tail);
        self.tail
            .extend_from_slice(b"\",\"object\":\"chat.completion.chunk\"}\n\n");
        let (out, ends, tail) = (&mut self.out, &mut self.ends, &self.tail);
        let (_, reason) = repeat(request, |first, word| {
            out.extend_from_slice(br#"data: {"choices":[{"delta":{"content":""#);
            if !first {
                out.push(b' ');
            }
            write_escaped(word, out);
            out.extend_from_slice(br#""},"finish_reason":null,"index":0"#);
            out.extend_from_slice(tail);
            ends.push(out.len());
        });
        out.extend_from_slice(br#"data: {"choices":[{"delta":{"content":null},"finish_reason":""#);
        out.extend_from_slice(reason.as_bytes());
        out.extend_from_slice(br#"","index":0"#);
        out.extend_from_slice(tail);
        ends.push(out.len());
        out.extend_from_slice(b"data: [DONE]\n\n");
        ends.push(out.len());
    }

    fn complete(&mut self, number: usize, request: &Request) {
        let out = &mut self.out;
        // The reason comes before the text, but is known only after it.
        self.tail.clear();
        let text = &mut self.tail;
        let (wrote, reason) = repeat(request, |first, word| {
            if !first {
                text.push(b' ');
            }
            write_escaped(word, text);
        });
        out.extend_from_slice(br#"{"choices":[{"finish_reason":""#);
        out.extend_from_slice(reason.as_bytes());
        out.extend_from_slice(br#"","index":0,"message":{"content":""#);
        out.extend_from_slice(text);
        let created = 1700000000 + number;
        write!(
            out,
            r#"","role":"assistant"}}}}],"created":{created},"id":"chatcmpl-{number:08}","model":""#
        )
        .unwrap();
        write_escaped(&request.model, out);
        let words = request.messages.iter();
        let read: usize = words.map(|message| message.content.words().count()).sum();
        write!(
            out,
            r#"","object":"chat.completion","usage":{{"completion_tokens":{wrote},"prompt_tokens":{read},"total_tokens":{}}}}}"#,
            read + wrote
        )
        .unwrap();
        self.ends.push(out.len());
    }
}

/// Passes on the words of the last message up to the limit or a stop word. Returns how
/// many there were and why they ended.
fn repeat(request: &Request, mut each: impl FnMut(bool, &str)) -> (usize, &'static str) {
    let limit = request.max_tokens.unwrap_or(64) as usize;
    let stops = request.stop.as_deref().unwrap_or_default();
    let mut count = 0;
    let last = &request.messages[request.messages.len() - 1];
    for word in last.content.words() {
        if stops.iter().any(|stop| stop == word) {
            break;
        }
        if count == limit {
            return (count, "length");
        }
        each(count == 0, word);
        count += 1;
    }
    (count, "stop")
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6801 };
    let lines: Vec<String> = (0..count).map(|_| rng.request()).collect();
    let mut server = Server::default();
    let started = Instant::now();
    for (number, line) in lines.iter().enumerate() {
        server.handle(number, line);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let mut start = 0;
    let mut checksum = 0;
    for &end in &server.ends {
        let sum: usize = server.out[start..end].iter().map(|&b| b as usize).sum();
        checksum = (checksum * 31 + sum) % 1000000007;
        start = end;
    }
    println!(
        "completions_api requests={count} valid={} streamed={} parts={} bytes={} temperature={:.1} checksum={checksum}",
        server.valid,
        server.streamed,
        server.ends.len(),
        server.out.len(),
        server.temperature
    );
}
