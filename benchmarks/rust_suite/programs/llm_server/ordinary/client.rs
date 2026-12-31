//! A client of the server: one request on a new connection.

use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::str::FromStr;

use crate::json::{self, Value};

/// A whole answer, or the events of a streamed one.
pub enum Body {
    Whole(Vec<u8>),
    Events(Vec<String>),
}

pub struct Response {
    pub status: u16,
    pub body: Body,
}

/// What the model said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelAnswer {
    pub finish: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub text: String,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

pub fn send(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> io::Result<Response> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_nodelay(true)?;
    let length = body.len();
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nhost: {address}\r\ncontent-length: {length}\r\n\r\n")
            .into_bytes();
    request.extend_from_slice(body);
    stream.write_all(&request)?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut read_line = |reader: &mut BufReader<TcpStream>| {
        line.clear();
        reader.read_line(&mut line)?;
        line.strip_suffix("\r\n")
            .map(str::to_owned)
            .ok_or_else(|| invalid("a line has no end"))
    };
    let first = read_line(&mut reader)?;
    let status = first.split(' ').nth(1).and_then(|word| word.parse().ok());
    let status = status.ok_or_else(|| invalid("the answer has no status"))?;
    let mut length = None;
    loop {
        let header = read_line(&mut reader)?;
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("content-length: ") {
            length = usize::from_str(value).ok();
        }
    }
    if let Some(length) = length {
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        return Ok(Response {
            status,
            body: Body::Whole(body),
        });
    }
    let mut events = Vec::new();
    loop {
        let size = read_line(&mut reader)?;
        let size = usize::from_str_radix(&size, 16).map_err(|_| invalid("a chunk has no size"))?;
        let mut chunk = vec![0; size + 2];
        reader.read_exact(&mut chunk)?;
        if size == 0 {
            return Ok(Response {
                status,
                body: Body::Events(events),
            });
        }
        chunk.truncate(size);
        let chunk = String::from_utf8(chunk).map_err(|_| invalid("a chunk is not text"))?;
        for event in chunk.split_terminator("\n\n") {
            let data = event
                .strip_prefix("data: ")
                .ok_or_else(|| invalid("an event has no data"))?;
            events.push(data.to_owned());
        }
    }
}

impl Response {
    /// The parts of an answer of the model, streamed or not.
    pub fn model_answer(&self) -> io::Result<ModelAnswer> {
        let broken = || invalid("the answer of the model is not as expected");
        match &self.body {
            Body::Whole(body) => read_whole(body).ok_or_else(broken),
            Body::Events(events) => read_events(events).ok_or_else(broken),
        }
    }
}

fn read_whole(body: &[u8]) -> Option<ModelAnswer> {
    let body = json::parse(body)?;
    let choice = body.get("choices").as_array()?.first()?;
    let text = match choice.get("message") {
        Value::Null => choice.get("text"),
        message => message.get("content"),
    };
    Some(ModelAnswer {
        finish: choice.get("finish_reason").as_str()?.to_owned(),
        prompt_tokens: body.get("usage").get("prompt_tokens").as_i64()?,
        completion_tokens: body.get("usage").get("completion_tokens").as_i64()?,
        text: text.as_str()?.to_owned(),
    })
}

fn read_events(events: &[String]) -> Option<ModelAnswer> {
    let (last, events) = events.split_last()?;
    if last != "[DONE]" {
        return None;
    }
    let mut text = String::new();
    let mut finish = None;
    let mut counts = None;
    for event in events {
        let event = json::parse(event.as_bytes())?;
        if let Some(choice) = event.get("choices").as_array()?.first() {
            let piece = match choice.get("delta") {
                Value::Null => choice.get("text"),
                delta => delta.get("content"),
            };
            text += piece.as_str().unwrap_or("");
            finish = choice
                .get("finish_reason")
                .as_str()
                .map(str::to_owned)
                .or(finish);
        }
        if let usage @ Value::Object(_) = event.get("usage") {
            counts = Some((
                usage.get("prompt_tokens").as_i64()?,
                usage.get("completion_tokens").as_i64()?,
            ));
        }
    }
    let (prompt_tokens, completion_tokens) = counts?;
    Some(ModelAnswer {
        finish: finish?,
        prompt_tokens,
        completion_tokens,
        text,
    })
}
