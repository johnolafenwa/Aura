//! Finds the tool calls in a reply while its bytes arrive.

use crate::json;
use crate::text::{is_space, trim};
use crate::value::Value;

#[derive(Clone, Debug)]
pub enum Call {
    Tool { name: String, args: Value },
    Malformed(String),
}

const OPEN: &[u8] = b"<call ";
const NAME: &[u8] = b"name=\"";
const ID: &[u8] = b" id=\"";
const CLOSE: &[u8] = b"</call>";
const LONGEST_NAME: usize = 64;

/// What the reader expects next. The number counts the bytes of a fixed text that have come.
enum State {
    Text(usize),
    NameStart(usize),
    Name,
    AfterName,
    IdStart(usize),
    Id(usize),
    AfterId,
    BodyStart,
    Body {
        depth: usize,
        in_text: bool,
        escaped: bool,
    },
    Close(usize),
    /// A malformed call goes on to the next closing tag.
    Skip(usize),
}

pub struct ReplyReader {
    state: State,
    text: Vec<u8>,
    name: Vec<u8>,
    body: Vec<u8>,
    calls: Vec<Call>,
}

/// How much of `wanted` has come after `byte`, when `done` bytes had come before. In the texts
/// searched for, only the first byte can start them anew.
fn advance(wanted: &[u8], done: usize, byte: u8) -> usize {
    if wanted[done] == byte {
        done + 1
    } else {
        usize::from(wanted[0] == byte)
    }
}

fn in_name(byte: u8) -> bool {
    !matches!(byte, b'"' | b'<' | b'>' | b'\n')
}

impl ReplyReader {
    pub fn new() -> ReplyReader {
        ReplyReader {
            state: State::Text(0),
            text: Vec::new(),
            name: Vec::new(),
            body: Vec::new(),
            calls: Vec::new(),
        }
    }

    /// Takes the next piece, which may end inside a character.
    pub fn read(&mut self, piece: &[u8]) {
        for &byte in piece {
            self.state = self.step(byte);
        }
    }

    fn malformed(&mut self, detail: &str, byte: u8) -> State {
        self.calls.push(Call::Malformed(detail.to_string()));
        State::Skip(advance(CLOSE, 0, byte))
    }

    fn step(&mut self, byte: u8) -> State {
        match self.state {
            State::Text(done) => {
                self.text.push(byte);
                let done = advance(OPEN, done, byte);
                if done < OPEN.len() {
                    return State::Text(done);
                }
                self.text.truncate(self.text.len() - OPEN.len());
                self.name.clear();
                self.body.clear();
                State::NameStart(0)
            }
            State::NameStart(done) if byte == NAME[done] => {
                if done + 1 < NAME.len() {
                    State::NameStart(done + 1)
                } else {
                    State::Name
                }
            }
            State::Name if in_name(byte) && self.name.len() < LONGEST_NAME => {
                self.name.push(byte);
                State::Name
            }
            State::Name if byte == b'"' && !self.name.is_empty() => State::AfterName,
            State::AfterName | State::AfterId if byte == b'>' => State::BodyStart,
            State::AfterName if byte == ID[0] => State::IdStart(1),
            State::IdStart(done) if byte == ID[done] => {
                if done + 1 < ID.len() {
                    State::IdStart(done + 1)
                } else {
                    State::Id(0)
                }
            }
            State::Id(length) if in_name(byte) && length < LONGEST_NAME => State::Id(length + 1),
            State::Id(1..) if byte == b'"' => State::AfterId,
            State::BodyStart if is_space(byte) => State::BodyStart,
            State::BodyStart if byte == b'{' => {
                self.body.push(byte);
                State::Body {
                    depth: 1,
                    in_text: false,
                    escaped: false,
                }
            }
            State::BodyStart => self.malformed("body", byte),
            State::Body {
                depth,
                in_text,
                escaped,
            } => {
                self.body.push(byte);
                if in_text {
                    return State::Body {
                        depth,
                        in_text: escaped || byte != b'"',
                        escaped: !escaped && byte == b'\\',
                    };
                }
                let depth = match byte {
                    b'{' | b'[' => depth + 1,
                    b'}' | b']' => depth - 1,
                    _ => depth,
                };
                if depth == 0 {
                    return State::Close(0);
                }
                State::Body {
                    depth,
                    in_text: byte == b'"',
                    escaped: false,
                }
            }
            State::Close(0) if is_space(byte) => State::Close(0),
            State::Close(done) if byte == CLOSE[done] => {
                if done + 1 < CLOSE.len() {
                    return State::Close(done + 1);
                }
                self.add_call();
                State::Text(0)
            }
            State::Close(_) => self.malformed("tail", byte),
            State::Skip(done) => {
                let done = advance(CLOSE, done, byte);
                if done < CLOSE.len() {
                    State::Skip(done)
                } else {
                    State::Text(0)
                }
            }
            _ => self.malformed("head", byte),
        }
    }

    fn add_call(&mut self) {
        let name = String::from_utf8_lossy(&self.name).into_owned();
        let body = String::from_utf8_lossy(&self.body);
        self.calls.push(match json::parse(&body) {
            Ok(args) => Call::Tool { name, args },
            Err(at) => Call::Malformed(format!("json at {at}")),
        });
    }

    /// The text outside calls and the calls.
    pub fn finish(mut self) -> (String, Vec<Call>) {
        if !matches!(self.state, State::Text(_) | State::Skip(_)) {
            self.calls.push(Call::Malformed("unclosed".to_string()));
        }
        let text = String::from_utf8_lossy(&self.text);
        (trim(&text).to_string(), self.calls)
    }
}
