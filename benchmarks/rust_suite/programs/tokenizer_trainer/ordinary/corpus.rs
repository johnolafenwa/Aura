//! Corpus files: JSON Lines with one document in the member `text` of each.

use crate::json::{self, Value};

/// The documents of a corpus file, and how many of its lines are not one.
#[derive(Default)]
pub struct Corpus {
    pub texts: Vec<String>,
    pub bad: usize,
}

pub fn read(bytes: &[u8]) -> Corpus {
    let mut corpus = Corpus::default();
    for piece in bytes.split(|&byte| byte == b'\n') {
        let line = piece.strip_suffix(b"\r").unwrap_or(piece);
        if line.is_empty() {
            continue;
        }
        match document(line) {
            Some(text) => corpus.texts.push(text),
            None => corpus.bad += 1,
        }
    }
    corpus
}

fn document(line: &[u8]) -> Option<String> {
    let Value::Object(mut members) = json::parse(line)? else {
        return None;
    };
    match members.remove("text")? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

pub fn write<S: AsRef<str>>(texts: impl IntoIterator<Item = S>) -> String {
    let mut out = String::new();
    for text in texts {
        write_document(&mut out, text.as_ref());
    }
    out
}

pub fn write_document(out: &mut String, text: &str) {
    out.push_str("{\"text\":");
    json::write_string(out, text);
    out.push_str("}\n");
}
