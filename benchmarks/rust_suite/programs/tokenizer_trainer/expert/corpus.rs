//! Corpus files: JSON Lines with one document in the member `text` of each.

use crate::json;
use crate::parallel::{map, ranges};
use crate::scan::to_escape;
use crate::texts::Block;
use std::ops::Range;

/// How many bytes of a file one thread reads at a time.
pub const BLOCK_BYTES: usize = 128 * 1024;
/// How many texts one thread writes at a time.
const WRITE_TEXTS: usize = 512;

/// The documents of a corpus file, and how many of its lines are not one.
pub struct Corpus {
    pub blocks: Vec<Block>,
    pub bad: usize,
}

/// Cuts a file into ranges of whole lines.
pub fn line_blocks(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut blocks = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let least = (start + BLOCK_BYTES).min(bytes.len());
        let end = memchr::memchr(b'\n', &bytes[least..]).map_or(bytes.len(), |at| least + at + 1);
        blocks.push(start..end);
        start = end;
    }
    blocks
}

pub fn read(bytes: &[u8]) -> Corpus {
    let parts = map(&line_blocks(bytes), |range| {
        let mut text = Vec::with_capacity(range.len());
        let mut ends = Vec::new();
        let bad = read_lines(&bytes[range.clone()], |document| {
            document.append_to(&mut text);
            ends.push(text.len());
        });
        // SAFETY: only whole texts were appended.
        let text = unsafe { String::from_utf8_unchecked(text) };
        (Block { text, ends }, bad)
    });
    let bad = parts.iter().map(|(_, bad)| bad).sum();
    Corpus {
        blocks: parts.into_iter().map(|(block, _)| block).collect(),
        bad,
    }
}

/// The text of a document as a line holds it.
pub enum Document<'a> {
    /// The inside of a JSON string that has only escapes of two characters.
    Escaped(&'a str),
    Text(String),
}

impl Document<'_> {
    pub fn append_to(&self, out: &mut Vec<u8>) {
        match self {
            Document::Text(text) => out.extend_from_slice(text.as_bytes()),
            Document::Escaped(text) => {
                let mut rest = text.as_bytes();
                loop {
                    let at = to_escape(rest);
                    out.extend_from_slice(&rest[..at]);
                    let Some(&escape) = rest.get(at + 1) else {
                        return;
                    };
                    out.push(simple_escape(escape).expect("checked before"));
                    rest = &rest[at + 2..];
                }
            }
        }
    }
}

/// The character of an escape that has two characters.
fn simple_escape(byte: u8) -> Option<u8> {
    Some(match byte {
        b'"' | b'\\' | b'/' => byte,
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        _ => return None,
    })
}

/// Gives each document of some lines to `take`, and counts the bad lines.
pub fn read_lines(bytes: &[u8], mut take: impl FnMut(Document)) -> usize {
    let text = simdutf8::basic::from_utf8(bytes).ok();
    let mut bad = 0;
    let mut start = 0;
    for end in memchr::memchr_iter(b'\n', bytes).chain([bytes.len()]) {
        let piece = &bytes[start..end];
        let line = piece.strip_suffix(b"\r").unwrap_or(piece);
        if !line.is_empty() {
            let simple = text.and_then(|text| simple_line(&text[start..start + line.len()]));
            match simple.or_else(|| any_line(line)) {
                Some(document) => take(document),
                None => bad += 1,
            }
        }
        start = end + 1;
    }
    bad
}

/// Reads a line in the form that this program writes, or gives up.
fn simple_line(line: &str) -> Option<Document<'_>> {
    let inside = line.strip_prefix("{\"text\":\"")?.strip_suffix("\"}")?;
    let mut rest = inside.as_bytes();
    loop {
        rest = &rest[to_escape(rest)..];
        match rest {
            [] => return Some(Document::Escaped(inside)),
            [b'\\', escape, tail @ ..] if simple_escape(*escape).is_some() => rest = tail,
            _ => return None,
        }
    }
}

fn any_line(line: &[u8]) -> Option<Document<'static>> {
    let value = json::parse(line)?;
    let text = value.get("text")?.as_str()?;
    Some(Document::Text(text.to_string()))
}

/// Appends `text` as a JSON string. Only ASCII characters are ever escaped.
fn write_string(out: &mut Vec<u8>, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    let mut rest = text.as_bytes();
    loop {
        let at = to_escape(rest);
        out.extend_from_slice(&rest[..at]);
        let Some(&byte) = rest.get(at) else {
            break;
        };
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            8 => out.extend_from_slice(b"\\b"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            12 => out.extend_from_slice(b"\\f"),
            b'\r' => out.extend_from_slice(b"\\r"),
            _ => {
                out.extend_from_slice(b"\\u00");
                out.push(HEX[usize::from(byte >> 4)]);
                out.push(HEX[usize::from(byte & 15)]);
            }
        }
        rest = &rest[at + 1..];
    }
    out.push(b'"');
}

fn write_block(texts: &[&str]) -> Vec<u8> {
    let size: usize = texts.iter().map(|text| text.len() + 16).sum();
    let mut out = Vec::with_capacity(size + size / 16);
    for text in texts {
        out.extend_from_slice(b"{\"text\":");
        write_string(&mut out, text);
        out.extend_from_slice(b"}\n");
    }
    out
}

/// The corpus file of `texts`, in pieces.
pub fn write(texts: &[&str]) -> Vec<Vec<u8>> {
    let blocks = ranges(texts.len(), WRITE_TEXTS);
    map(&blocks, |range| write_block(&texts[range.clone()]))
}

/// The same pieces, made by this thread one at a time.
pub fn write_slowly<'a>(texts: &'a [&str]) -> impl Iterator<Item = Vec<u8>> + 'a {
    texts.chunks(WRITE_TEXTS).map(write_block)
}
