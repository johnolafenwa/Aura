//! The HTTP API: routes, the fields of a request with their checks, and answers.

use crate::engine::Finish;
use crate::json::{self, Object, Value};
use crate::sampler::Sampling;
use crate::tokenizer::{Kept, Special, Tokenizer};

const LARGEST: i64 = 1_000_000;
const MAX_STOPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Chat,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Health,
    Models,
    Metrics,
    Generate(Endpoint),
}

/// An answer that is ready at once.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
}

impl Reply {
    pub fn json(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "application/json",
            body,
        }
    }
}

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub param: Option<String>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            param: None,
        }
    }

    fn about(status: u16, code: &'static str, param: &str, message: String) -> Self {
        Self {
            status,
            code,
            message,
            param: Some(param.to_owned()),
        }
    }

    fn wrong_type(field: &str, kind: &str) -> Self {
        Self::about(
            400,
            "wrong_type",
            field,
            format!("`{field}` must be {kind}"),
        )
    }

    fn out_of_range(field: &str, range: &str) -> Self {
        Self::about(
            400,
            "out_of_range",
            field,
            format!("`{field}` must be {range}"),
        )
    }

    pub fn into_reply(self) -> Reply {
        let kind = if self.status == 429 {
            "rate_limit_error"
        } else {
            "invalid_request_error"
        };
        let message = json::quoted(&self.message);
        let param = self
            .param
            .map_or("null".to_owned(), |param| json::quoted(&param));
        let body = format!(
            "{{\"error\":{{\"code\":\"{}\",\"message\":{message},\"param\":{param},\"type\":\"{kind}\"}}}}",
            self.code
        );
        Reply::json(self.status, body)
    }
}

type Checked<T> = Result<T, ApiError>;

pub fn route(method: &str, target: &str) -> Checked<Route> {
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let (allowed, route) = match path {
        "/health" => ("GET", Route::Health),
        "/v1/models" => ("GET", Route::Models),
        "/metrics" => ("GET", Route::Metrics),
        "/v1/chat/completions" => ("POST", Route::Generate(Endpoint::Chat)),
        "/v1/completions" => ("POST", Route::Generate(Endpoint::Text)),
        _ => {
            return Err(ApiError::new(
                404,
                "not_found",
                format!("there is no `{path}`"),
            ))
        }
    };
    if method != allowed {
        let message = format!("`{path}` does not take {method}");
        return Err(ApiError::new(405, "method_not_allowed", message));
    }
    Ok(route)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

pub enum Prompt {
    Chat(Vec<(Role, String)>),
    Text(String),
}

/// A checked request to the model.
pub struct Generation {
    pub prompt: Prompt,
    pub max_tokens: usize,
    pub sampling: Sampling,
    pub seed: u64,
    pub stops: Vec<String>,
    pub stream: bool,
    pub include_usage: bool,
    pub user: String,
}

/// An object whose fields are checked one after the other.
struct Fields<'a> {
    object: &'a Object,
    /// What stands before the names, such as `messages[2].`.
    prefix: String,
}

impl<'a> Fields<'a> {
    fn new(object: &'a Object, prefix: String, known: &[&str]) -> Checked<Self> {
        let fields = Self { object, prefix };
        match object.keys().find(|name| !known.contains(&name.as_str())) {
            Some(name) => {
                let path = fields.path(name);
                Err(ApiError::about(
                    400,
                    "unknown_field",
                    &path,
                    format!("`{path}` is not a known field"),
                ))
            }
            None => Ok(fields),
        }
    }

    fn path(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    fn optional(&self, name: &str) -> Option<&'a Value> {
        self.object.get(name).filter(|value| **value != Value::Null)
    }

    fn required(&self, name: &str) -> Checked<&'a Value> {
        self.optional(name).ok_or_else(|| {
            let path = self.path(name);
            ApiError::about(400, "missing_field", &path, format!("`{path}` is required"))
        })
    }

    fn wrong_type(&self, name: &str, kind: &str) -> ApiError {
        ApiError::wrong_type(&self.path(name), kind)
    }

    fn string(&self, name: &str) -> Checked<&'a str> {
        self.required(name)?
            .as_str()
            .ok_or_else(|| self.wrong_type(name, "a string"))
    }

    fn integer(
        &self,
        name: &str,
        default: i64,
        least: i64,
        range: &str,
        most: i64,
    ) -> Checked<i64> {
        let Some(value) = self.optional(name) else {
            return Ok(default);
        };
        let value = value
            .as_i64()
            .ok_or_else(|| self.wrong_type(name, "an integer"))?;
        if (least..=most).contains(&value) {
            Ok(value)
        } else {
            Err(ApiError::out_of_range(&self.path(name), range))
        }
    }

    fn number(&self, name: &str, default: f64, range: &NumberRange) -> Checked<f64> {
        let Some(value) = self.optional(name) else {
            return Ok(default);
        };
        let value = value
            .as_f64()
            .ok_or_else(|| self.wrong_type(name, "a number"))?;
        if (range.holds)(value) {
            Ok(value)
        } else {
            Err(ApiError::out_of_range(&self.path(name), range.text))
        }
    }

    fn boolean(&self, name: &str) -> Checked<bool> {
        let Some(value) = self.optional(name) else {
            return Ok(false);
        };
        value
            .as_bool()
            .ok_or_else(|| self.wrong_type(name, "a boolean"))
    }
}

pub struct NumberRange {
    pub holds: fn(f64) -> bool,
    text: &'static str,
}

pub const TEMPERATURE: NumberRange = NumberRange {
    holds: |x| (0.0..=2.0).contains(&x),
    text: "between 0 and 2",
};
pub const TOP_P: NumberRange = NumberRange {
    holds: |x| x > 0.0 && x <= 1.0,
    text: "above 0 and at most 1",
};
pub const PENALTY: NumberRange = NumberRange {
    holds: |x| (0.01..=2.0).contains(&x),
    text: "between 0.01 and 2",
};

pub fn parse_generation(endpoint: Endpoint, body: &[u8], model: &str) -> Checked<Generation> {
    let body = json::parse(body)
        .ok_or_else(|| ApiError::new(400, "invalid_json", "the body is not valid JSON"))?;
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::new(400, "wrong_type", "the body must be an object"))?;
    let known = [
        "model",
        if endpoint == Endpoint::Chat {
            "messages"
        } else {
            "prompt"
        },
        "max_tokens",
        "temperature",
        "top_k",
        "top_p",
        "repetition_penalty",
        "seed",
        "stop",
        "stream",
        "stream_options",
        "user",
    ];
    let fields = Fields::new(object, String::new(), &known)?;
    let name = fields.string("model")?;
    let prompt = match endpoint {
        Endpoint::Chat => Prompt::Chat(parse_messages(&fields)?),
        Endpoint::Text => Prompt::Text(fields.string("prompt")?.to_owned()),
    };
    let max_tokens = fields.integer("max_tokens", 64, 1, "between 1 and 1000000", LARGEST)?;
    let temperature = fields.number("temperature", 1.0, &TEMPERATURE)?;
    let top_k = fields.integer("top_k", 0, 0, "between 0 and 1000000", LARGEST)?;
    let top_p = fields.number("top_p", 1.0, &TOP_P)?;
    let penalty = fields.number("repetition_penalty", 1.0, &PENALTY)?;
    let seed = fields.integer("seed", 0, 0, "at least 0", i64::MAX)?;
    let stops = match fields.optional("stop") {
        Some(value) => parse_stops(value)?,
        None => Vec::new(),
    };
    let stream = fields.boolean("stream")?;
    let include_usage = match fields.optional("stream_options") {
        Some(value) => {
            let options = value
                .as_object()
                .ok_or_else(|| fields.wrong_type("stream_options", "an object"))?;
            Fields::new(options, "stream_options.".into(), &["include_usage"])?
                .boolean("include_usage")?
        }
        None => false,
    };
    let user = match fields.optional("user") {
        Some(_) => fields.string("user")?.to_owned(),
        None => String::new(),
    };
    if name != model {
        let message = format!("there is no model `{name}`");
        return Err(ApiError::about(404, "model_not_found", "model", message));
    }
    Ok(Generation {
        prompt,
        max_tokens: max_tokens as usize,
        sampling: Sampling {
            temperature,
            top_k: top_k as usize,
            top_p,
            penalty,
        },
        seed: seed as u64,
        stops,
        stream,
        include_usage,
        user,
    })
}

fn parse_messages(fields: &Fields) -> Checked<Vec<(Role, String)>> {
    let messages = fields
        .required("messages")?
        .as_array()
        .ok_or_else(|| fields.wrong_type("messages", "an array"))?;
    if messages.is_empty() {
        return Err(ApiError::out_of_range("messages", "at least one message"));
    }
    messages
        .iter()
        .enumerate()
        .map(|(place, item)| parse_message(item, &format!("messages[{place}]")))
        .collect()
}

fn parse_message(item: &Value, path: &str) -> Checked<(Role, String)> {
    let object = item
        .as_object()
        .ok_or_else(|| ApiError::wrong_type(path, "an object"))?;
    let fields = Fields::new(object, format!("{path}."), &["role", "content"])?;
    let role = match fields.string("role")? {
        "system" => Role::System,
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => {
            return Err(ApiError::out_of_range(
                &fields.path("role"),
                "one of system, user, assistant",
            ))
        }
    };
    let content = match fields.required("content")? {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let path = fields.path("content");
            let texts = parts.iter().enumerate();
            texts
                .map(|(place, part)| parse_part(part, &format!("{path}[{place}]")))
                .collect::<Checked<_>>()?
        }
        _ => return Err(fields.wrong_type("content", "a string or an array of parts")),
    };
    Ok((role, content))
}

fn parse_part<'a>(part: &'a Value, path: &str) -> Checked<&'a str> {
    let object = part
        .as_object()
        .ok_or_else(|| ApiError::wrong_type(path, "an object"))?;
    let fields = Fields::new(object, format!("{path}."), &["type", "text"])?;
    if fields.string("type")? != "text" {
        return Err(ApiError::out_of_range(&fields.path("type"), "text"));
    }
    fields.string("text")
}

fn parse_stops(value: &Value) -> Checked<Vec<String>> {
    let stops = match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(place, item)| {
                let text = item.as_str().map(str::to_owned);
                text.ok_or_else(|| ApiError::wrong_type(&format!("stop[{place}]"), "a string"))
            })
            .collect::<Checked<_>>()?,
        _ => {
            return Err(ApiError::wrong_type(
                "stop",
                "a string or an array of strings",
            ))
        }
    };
    if stops_fit(&stops) {
        Ok(stops)
    } else {
        Err(ApiError::out_of_range(
            "stop",
            "at most 4 non-empty strings",
        ))
    }
}

pub fn stops_fit(stops: &[String]) -> bool {
    stops.len() <= MAX_STOPS && stops.iter().all(|stop| !stop.is_empty())
}

impl Prompt {
    pub fn tokens(&self, tokenizer: &Tokenizer, kept: &mut Kept) -> Vec<u32> {
        let mut tokens = vec![tokenizer.special(Special::Begin)];
        match self {
            Prompt::Text(text) => tokenizer.encode(text, kept, &mut tokens),
            Prompt::Chat(messages) => {
                for (role, content) in messages {
                    tokens.push(tokenizer.special(match role {
                        Role::System => Special::System,
                        Role::User => Special::User,
                        Role::Assistant => Special::Assistant,
                    }));
                    tokenizer.encode(content, kept, &mut tokens);
                    tokens.push(tokenizer.special(Special::End));
                }
                tokens.push(tokenizer.special(Special::Assistant));
            }
        }
        tokens
    }

    fn field(&self) -> &'static str {
        match self {
            Prompt::Chat(_) => "messages",
            Prompt::Text(_) => "prompt",
        }
    }

    pub fn check_length(&self, tokens: usize, max_tokens: usize, context: usize) -> Checked<()> {
        if tokens + max_tokens <= context {
            return Ok(());
        }
        let message = format!(
            "the prompt has {tokens} tokens and max_tokens is {max_tokens}, but the context holds {context}"
        );
        Err(ApiError::about(
            400,
            "context_length_exceeded",
            self.field(),
            message,
        ))
    }
}

pub fn models_body(name: &str, created: u64) -> String {
    let name = json::quoted(name);
    format!(
        "{{\"data\":[{{\"created\":{created},\"id\":{name},\"object\":\"model\",\"owned_by\":\"local\"}}],\"object\":\"list\"}}"
    )
}

pub struct Usage {
    pub prompt: usize,
    pub completion: usize,
    pub cached: usize,
}

impl Usage {
    fn json(&self) -> String {
        format!(
            "{{\"completion_tokens\":{},\"prompt_tokens\":{},\"prompt_tokens_details\":{{\"cached_tokens\":{}}},\"total_tokens\":{}}}",
            self.completion,
            self.prompt,
            self.cached,
            self.prompt + self.completion
        )
    }
}

/// Writes the answers to one request.
#[derive(Clone)]
pub struct Answer {
    endpoint: Endpoint,
    /// The fields `created`, `id` and `model` as JSON.
    origin: String,
    /// What follows the choices of an event, up to the last bracket.
    end: String,
}

impl Answer {
    pub fn new(endpoint: Endpoint, number: u64, model: &str, created: u64) -> Self {
        let (kind, object) = match endpoint {
            Endpoint::Chat => ("chatcmpl", "chat.completion.chunk"),
            Endpoint::Text => ("cmpl", "text_completion"),
        };
        let model = json::quoted(model);
        let origin = format!("\"created\":{created},\"id\":\"{kind}-{number}\",\"model\":{model}");
        Self {
            endpoint,
            end: format!("],{origin},\"object\":\"{object}\""),
            origin,
        }
    }

    pub fn plain(&self, text: &str, finish: Finish, usage: &Usage) -> String {
        let (finish, text, usage, origin) = (
            finish.name(),
            json::quoted(text),
            usage.json(),
            &self.origin,
        );
        match self.endpoint {
            Endpoint::Chat => format!(
                "{{\"choices\":[{{\"finish_reason\":\"{finish}\",\"index\":0,\"message\":{{\"content\":{text},\"role\":\"assistant\"}}}}],{origin},\"object\":\"chat.completion\",\"usage\":{usage}}}"
            ),
            Endpoint::Text => format!(
                "{{\"choices\":[{{\"finish_reason\":\"{finish}\",\"index\":0,\"text\":{text}}}],{origin},\"object\":\"text_completion\",\"usage\":{usage}}}"
            ),
        }
    }

    /// The event before the first text, if there is one. Events end with an empty line.
    pub fn first_event(&self, out: &mut String) {
        if self.endpoint == Endpoint::Chat {
            out.push_str(EVENT);
            out.push_str("{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":null,\"index\":0}");
            self.end_event(out);
        }
    }

    pub fn text_event(&self, out: &mut String, text: &str) {
        out.push_str(EVENT);
        match self.endpoint {
            Endpoint::Chat => {
                out.push_str("{\"delta\":{\"content\":");
                json::write_string(out, text);
                out.push_str("},\"finish_reason\":null,\"index\":0}");
            }
            Endpoint::Text => {
                out.push_str("{\"finish_reason\":null,\"index\":0,\"text\":");
                json::write_string(out, text);
                out.push('}');
            }
        }
        self.end_event(out);
    }

    /// The events after the last text.
    pub fn last_events(&self, out: &mut String, finish: Finish, usage: Option<&Usage>) {
        out.push_str(EVENT);
        let (before, after) = match self.endpoint {
            Endpoint::Chat => ("{\"delta\":{},\"finish_reason\":\"", "\",\"index\":0}"),
            Endpoint::Text => ("{\"finish_reason\":\"", "\",\"index\":0,\"text\":\"\"}"),
        };
        out.push_str(before);
        out.push_str(finish.name());
        out.push_str(after);
        self.end_event(out);
        if let Some(usage) = usage {
            out.push_str(EVENT);
            out.push_str(&self.end);
            out.push_str(",\"usage\":");
            out.push_str(&usage.json());
            out.push_str("}\n\n");
        }
        out.push_str("data: [DONE]\n\n");
    }

    fn end_event(&self, out: &mut String) {
        out.push_str(&self.end);
        out.push_str("}\n\n");
    }
}

/// How each event but the last starts.
const EVENT: &str = "data: {\"choices\":[";
