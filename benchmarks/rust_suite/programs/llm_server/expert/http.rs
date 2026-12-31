//! HTTP/1.1 as bytes: reading one request and writing the parts of an answer.

use crate::api::{ApiError, Reply};

const MAX_HEAD: usize = 16_384;
const MAX_BODY: usize = 524_288;

pub const STREAM_HEAD: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
    cache-control: no-cache\r\nconnection: close\r\ntransfer-encoding: chunked\r\n\r\n";
pub const LAST_CHUNK: &str = "0\r\n\r\n";

#[derive(Debug, PartialEq, Eq)]
pub struct HttpRequest<'a> {
    pub method: &'a str,
    pub target: &'a str,
    pub body: &'a [u8],
}

/// Reads the request at the start of `data`. Gives nothing if there is more to come.
pub fn parse_request(data: &[u8]) -> Result<Option<HttpRequest<'_>>, ApiError> {
    let end = memchr::memmem::find(&data[..data.len().min(MAX_HEAD)], b"\r\n\r\n");
    let Some(end) = end else {
        if data.len() > MAX_HEAD {
            return Err(ApiError::new(
                431,
                "head_too_large",
                "the head of the request is too large",
            ));
        }
        return Ok(None);
    };
    let bad = || ApiError::new(400, "bad_request", "the request is not valid HTTP");
    let head = parse_head(&data[..end]).ok_or_else(bad)?;
    if head.has_coding {
        let message = "the server does not read this transfer coding";
        return Err(ApiError::new(501, "not_implemented", message));
    }
    if head.length > MAX_BODY {
        return Err(ApiError::new(
            413,
            "body_too_large",
            "the body is too large",
        ));
    }
    let body = data[end + 4..].get(..head.length);
    Ok(body.map(|body| HttpRequest {
        method: head.method,
        target: head.target,
        body,
    }))
}

struct Head<'a> {
    method: &'a str,
    target: &'a str,
    length: usize,
    has_coding: bool,
}

fn parse_head(head: &[u8]) -> Option<Head<'_>> {
    let head = std::str::from_utf8(head)
        .ok()
        .filter(|head| head.is_ascii())?;
    let mut lines = head.split("\r\n");
    let mut words = lines.next()?.split(' ');
    let (method, target, version) = (words.next()?, words.next()?, words.next()?);
    if method.is_empty() || target.is_empty() || words.next().is_some() {
        return None;
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return None;
    }
    let mut length = "0";
    let mut has_coding = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.contains([' ', '\t']) {
            return None;
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim_matches([' ', '\t']);
        }
        has_coding |= name.eq_ignore_ascii_case("transfer-encoding");
    }
    if length.is_empty() || !length.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // Only a number that is far too large does not parse now.
    Some(Head {
        method,
        target,
        length: length.parse().unwrap_or(usize::MAX),
        has_coding,
    })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        _ => unreachable!("no answer has status {status}"),
    }
}

pub fn write_reply(out: &mut Vec<u8>, reply: &Reply) {
    let Reply {
        status,
        content_type,
        body,
    } = reply;
    let head = format!(
        "HTTP/1.1 {status} {}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        reason(*status),
        body.len()
    );
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(body.as_bytes());
}

/// Writes events as one chunk.
pub fn write_events(out: &mut Vec<u8>, events: &str) {
    let mut digits = [0; 16];
    let mut at = digits.len();
    let mut size = events.len();
    while size > 0 {
        at -= 1;
        digits[at] = b"0123456789abcdef"[size % 16];
        size /= 16;
    }
    out.extend_from_slice(&digits[at..]);
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(events.as_bytes());
    out.extend_from_slice(b"\r\n");
}
