//! Finds the tool calls in a reply.

use crate::bytes::find_special;
use crate::json;
use crate::text::{is_space, trim};
use crate::value::Value;
use memchr::memmem::find;

#[derive(Clone, Debug)]
pub enum Call {
    Tool { name: String, args: Value },
    Malformed(String),
}

const LONGEST_NAME: usize = 64;

/// Why a call is not one, and the byte where that shows. Without a byte it has no end.
struct Bad(&'static str, Option<usize>);

/// The text outside calls and the calls. It does not matter in what pieces the bytes came.
pub fn read(reply: &str) -> (String, Vec<Call>) {
    let mut calls = Vec::new();
    let mut text = String::new();
    let mut rest = reply;
    while let Some(start) = find(rest.as_bytes(), b"<call ") {
        text.push_str(&rest[..start]);
        rest = &rest[start + 6..];
        let end = match read_call(rest) {
            Ok((call, end)) => {
                calls.push(call);
                Some(end)
            }
            Err(Bad(_, None)) => {
                calls.push(Call::Malformed("unclosed".to_string()));
                None
            }
            // It goes on to the next closing tag.
            Err(Bad(detail, Some(at))) => {
                calls.push(Call::Malformed(detail.to_string()));
                find(&rest.as_bytes()[at..], b"</call>").map(|end| at + end + 7)
            }
        };
        rest = end.map_or("", |end| &rest[end..]);
    }
    if text.is_empty() {
        return (trim(rest).to_string(), calls);
    }
    text.push_str(rest);
    (trim(&text).to_string(), calls)
}

/// Goes over a fixed text.
fn expect(bytes: &[u8], at: &mut usize, wanted: &[u8], detail: &'static str) -> Result<(), Bad> {
    for byte in wanted {
        if bytes.get(*at) != Some(byte) {
            return Err(Bad(detail, (*at < bytes.len()).then_some(*at)));
        }
        *at += 1;
    }
    Ok(())
}

/// Reads a name and the quote after it.
fn read_name<'a>(text: &'a str, at: &mut usize) -> Result<&'a str, Bad> {
    let bytes = text.as_bytes();
    let start = *at;
    let in_name = |byte: &&u8| !matches!(byte, b'"' | b'<' | b'>' | b'\n');
    let length = bytes[start..]
        .iter()
        .take(LONGEST_NAME)
        .take_while(in_name)
        .count();
    *at += length;
    if length == 0 && bytes.get(*at) == Some(&b'"') {
        return Err(Bad("head", Some(*at)));
    }
    expect(bytes, at, b"\"", "head")?;
    Ok(&text[start..*at - 1])
}

/// Reads a call from after its `<call `. Also gives the place after it.
fn read_call(text: &str) -> Result<(Call, usize), Bad> {
    let bytes = text.as_bytes();
    let mut at = 0;
    expect(bytes, &mut at, b"name=\"", "head")?;
    let name = read_name(text, &mut at)?;
    if bytes.get(at) == Some(&b' ') {
        expect(bytes, &mut at, b" id=\"", "head")?;
        read_name(text, &mut at)?;
    }
    expect(bytes, &mut at, b">", "head")?;
    skip_space(bytes, &mut at);
    let start = at;
    expect(bytes, &mut at, b"{", "body")?;
    let mut depth = 1;
    while depth > 0 {
        match bytes.get(at).ok_or(Bad("", None))? {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => at = end_of_text(bytes, at + 1).ok_or(Bad("", None))?,
            _ => {}
        }
        at += 1;
    }
    let body = &text[start..at];
    skip_space(bytes, &mut at);
    expect(bytes, &mut at, b"</call>", "tail")?;
    let call = match json::parse(body) {
        Ok(args) => Call::Tool {
            name: name.to_string(),
            args,
        },
        Err(at) => Call::Malformed(format!("json at {at}")),
    };
    Ok((call, at))
}

fn skip_space(bytes: &[u8], at: &mut usize) {
    while bytes.get(*at).copied().is_some_and(is_space) {
        *at += 1;
    }
}

/// The place of the quote that ends a text.
fn end_of_text(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        at += find_special(bytes.get(at..)?);
        match bytes.get(at)? {
            b'"' => return Some(at),
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
}
