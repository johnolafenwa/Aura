//! Reading and writing CSV files.

use crate::column::Column;
use crate::error::{Error, Result};
use crate::texts;
use crate::value::{self, Type};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq)]
enum Quotes {
    None,
    Around,
    /// Around it and, doubled, in it.
    Inside,
}

/// The place of a field in the text, without the quotes around it.
#[derive(Clone, Copy)]
pub struct Field {
    start: usize,
    end: usize,
    quotes: Quotes,
}

/// What a field holds for a column of some type.
pub enum Parsed {
    Null,
    Value(i64),
    Bad,
}

pub struct Reader<'a> {
    text: &'a str,
    /// A bit for each byte that is a comma or ends a line.
    marks: Vec<u64>,
    at: usize,
    /// For the text of a field with quotes inside.
    unquoted: String,
}

/// The bits of the bytes that are a comma or end a line.
#[cfg(target_arch = "x86_64")]
fn mark_block(block: &[u8; 64]) -> u64 {
    use std::arch::x86_64::*;
    let mut marks = 0;
    for part in 0..4 {
        // SAFETY: every x86-64 has SSE2, and the block has 64 bytes.
        unsafe {
            let bytes = _mm_loadu_si128(block.as_ptr().add(part * 16).cast());
            let commas = _mm_cmpeq_epi8(bytes, _mm_set1_epi8(b',' as i8));
            let ends = _mm_cmpeq_epi8(bytes, _mm_set1_epi8(b'\n' as i8));
            let mask = _mm_movemask_epi8(_mm_or_si128(commas, ends));
            marks |= u64::from(mask as u32) << (part * 16);
        }
    }
    marks
}

#[cfg(not(target_arch = "x86_64"))]
fn mark_block(block: &[u8; 64]) -> u64 {
    let marks = block.iter().map(|&byte| byte == b',' || byte == b'\n');
    marks
        .rev()
        .fold(0, |marks, mark| marks << 1 | u64::from(mark))
}

fn mark(text: &[u8]) -> Vec<u64> {
    let mut marks = Vec::with_capacity(text.len() / 64 + 1);
    let (blocks, rest) = text.as_chunks::<64>();
    marks.extend(blocks.iter().map(mark_block));
    let mut last = [0; 64];
    last[..rest.len()].copy_from_slice(rest);
    marks.push(mark_block(&last));
    marks
}

/// Reads a file, which must be UTF-8.
pub fn read_file(path: &std::path::Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    if simdutf8::basic::from_utf8(&bytes).is_err() {
        return Err(Error::Io);
    }
    // SAFETY: it was checked.
    Ok(unsafe { String::from_utf8_unchecked(bytes) })
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Self {
        Reader {
            text,
            marks: mark(text.as_bytes()),
            at: 0,
            unquoted: String::new(),
        }
    }

    /// The first comma or end of a line from a place on, or the end of the text.
    #[inline]
    fn next_mark(&self, from: usize) -> usize {
        let mut word = from / 64;
        let mut marks = self.marks[word] >> (from % 64) << (from % 64);
        while marks == 0 {
            word += 1;
            if word >= self.marks.len() {
                return self.text.len();
            }
            marks = self.marks[word];
        }
        word * 64 + marks.trailing_zeros() as usize
    }

    /// Reads the next record into `fields` and tells if it is a good one. Gives
    /// `None` at the end of the file.
    pub fn read(&mut self, fields: &mut Vec<Field>) -> Option<bool> {
        fields.clear();
        let bytes = self.text.as_bytes();
        loop {
            match bytes.get(self.at) {
                None => return None,
                Some(b'\n') => self.at += 1,
                Some(b'\r') if bytes.get(self.at + 1) == Some(&b'\n') => self.at += 2,
                _ => break,
            }
        }
        loop {
            let start = self.at;
            if bytes.get(start) == Some(&b'"') {
                let Some(field) = self.read_quoted() else {
                    return Some(false);
                };
                fields.push(field);
            } else {
                let end = self.next_mark(start);
                self.at = end;
                let ends_line = bytes.get(end) == Some(&b'\n');
                let has_return = ends_line && end > start && bytes[end - 1] == b'\r';
                fields.push(Field {
                    start,
                    end: end - usize::from(has_return),
                    quotes: Quotes::None,
                });
            }
            // The reader is at a comma, at the end of a line or at the end of the text.
            match bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(_) => {
                    self.at += 1;
                    return Some(true);
                }
                None => return Some(true),
            }
        }
    }

    /// Reads a field in quotes, and gives nothing when it makes the record bad. Then
    /// the reader is at the next record.
    fn read_quoted(&mut self) -> Option<Field> {
        let bytes = self.text.as_bytes();
        let start = self.at + 1;
        let mut at = start;
        let mut quotes = Quotes::Around;
        loop {
            let Some(quote) = memchr::memchr(b'"', &bytes[at..]) else {
                self.at = bytes.len();
                return None;
            };
            at += quote + 1;
            if bytes.get(at) != Some(&b'"') {
                break;
            }
            quotes = Quotes::Inside;
            at += 1;
        }
        let end = at - 1;
        if bytes[at..].starts_with(b"\r\n") {
            at += 1;
        }
        if !matches!(bytes.get(at), None | Some(b',' | b'\n')) {
            let rest = memchr::memchr(b'\n', &bytes[at..]);
            self.at = rest.map_or(bytes.len(), |rest| at + rest + 1);
            return None;
        }
        self.at = at;
        Some(Field { start, end, quotes })
    }

    #[inline]
    fn field_text(&mut self, field: Field) -> &str {
        let text = &self.text[field.start..field.end];
        if field.quotes == Quotes::Inside {
            self.unquoted = text.replace("\"\"", "\"");
            &self.unquoted
        } else {
            text
        }
    }

    #[inline]
    pub fn parse(&mut self, field: Field, kind: Type) -> Parsed {
        if field.start == field.end && field.quotes == Quotes::None {
            return Parsed::Null;
        }
        if kind == Type::Str && field.quotes != Quotes::Inside {
            return Parsed::Value(texts::number_in(self.text, field.start, field.end));
        }
        value::parse_value(self.field_text(field), kind).map_or(Parsed::Bad, Parsed::Value)
    }

    /// Reads the header, whose names must all be different.
    pub fn read_header(&mut self) -> Result<Vec<String>> {
        let mut fields = Vec::new();
        if self.read(&mut fields) != Some(true) {
            return Err(Error::Header);
        }
        let names = fields
            .into_iter()
            .map(|field| self.field_text(field).to_string());
        let names: Vec<String> = names.collect();
        let different: HashSet<&String> = names.iter().collect();
        if different.len() < names.len() {
            return Err(Error::Header);
        }
        Ok(names)
    }
}

pub fn write_text(out: &mut Vec<u8>, text: &str) {
    let is_special = |byte: &u8| matches!(byte, b',' | b'"' | b'\n' | b'\r');
    if !text.is_empty() && !text.as_bytes().iter().any(is_special) {
        out.extend_from_slice(text.as_bytes());
        return;
    }
    out.push(b'"');
    for byte in text.bytes() {
        if byte == b'"' {
            out.push(b'"');
        }
        out.push(byte);
    }
    out.push(b'"');
}

pub fn write_header<'a>(out: &mut Vec<u8>, names: impl Iterator<Item = &'a String>) {
    for (place, name) in names.enumerate() {
        if place > 0 {
            out.push(b',');
        }
        write_text(out, name);
    }
    out.push(b'\n');
}

/// Writes one row of some columns with a comma after each value.
#[inline]
pub fn write_row(out: &mut Vec<u8>, columns: &[&Column], row: usize) {
    for column in columns {
        if column.is_valid(row) {
            match column.kind {
                Type::Str => write_text(out, texts::text(column.numbers[row])),
                kind => value::write_number(out, column.numbers[row], kind),
            }
        }
        out.push(b',');
    }
}

/// Ends a row whose last value has a comma after it.
pub fn end_row(out: &mut [u8]) {
    if let Some(last) = out.last_mut() {
        *last = b'\n';
    }
}
