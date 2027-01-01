//! Reading and writing CSV files.

use crate::column::{Data, Table};
use crate::error::{Error, Result};
use crate::value::{self, Type, Value};
use std::borrow::Cow;
use std::collections::HashSet;

pub struct Field<'a> {
    text: Cow<'a, str>,
    quoted: bool,
}

/// What a field holds for a column of some type.
pub enum Parsed {
    Null,
    Value(Value),
    Bad,
}

impl Field<'_> {
    pub fn parse(&self, kind: Type) -> Parsed {
        if self.text.is_empty() && !self.quoted {
            return Parsed::Null;
        }
        value::parse_value(&self.text, kind).map_or(Parsed::Bad, Parsed::Value)
    }
}

pub struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Self {
        Reader { text, at: 0 }
    }

    /// Reads the next record into `fields` and tells if it is a good one. Gives
    /// `None` at the end of the file.
    pub fn read(&mut self, fields: &mut Vec<Field<'a>>) -> Option<bool> {
        fields.clear();
        self.skip_empty_lines();
        if self.at == self.text.len() {
            return None;
        }
        loop {
            let good = if self.text.as_bytes()[self.at..].starts_with(b"\"") {
                self.read_quoted(fields)
            } else {
                self.read_plain(fields);
                true
            };
            if !good {
                return Some(false);
            }
            if self.skip_line_end() {
                return Some(true);
            }
            self.at += 1; // the comma
            if self.at == self.text.len() {
                let text = Cow::Borrowed("");
                fields.push(Field {
                    text,
                    quoted: false,
                });
                return Some(true);
            }
        }
    }

    fn skip_empty_lines(&mut self) {
        let bytes = self.text.as_bytes();
        loop {
            match &bytes[self.at..] {
                [b'\n', ..] => self.at += 1,
                [b'\r', b'\n', ..] => self.at += 2,
                _ => return,
            }
        }
    }

    /// Steps over the end of a line, when the reader is at one or at the end of the file.
    fn skip_line_end(&mut self) -> bool {
        match &self.text.as_bytes()[self.at..] {
            [] => {}
            [b'\n', ..] => self.at += 1,
            [b'\r', b'\n', ..] => self.at += 2,
            _ => return false,
        }
        true
    }

    fn read_plain(&mut self, fields: &mut Vec<Field<'a>>) {
        let rest = &self.text[self.at..];
        let end = rest
            .bytes()
            .position(|byte| byte == b',' || byte == b'\n')
            .unwrap_or(rest.len());
        let mut text = &rest[..end];
        if rest[end..].starts_with('\n') {
            text = text.strip_suffix('\r').unwrap_or(text);
        }
        self.at += text.len();
        fields.push(Field {
            text: Cow::Borrowed(text),
            quoted: false,
        });
    }

    /// Reads a field in quotes, and gives false when it makes the record bad. Then
    /// the reader is at the next record.
    fn read_quoted(&mut self, fields: &mut Vec<Field<'a>>) -> bool {
        self.at += 1;
        let mut text = Cow::Borrowed("");
        loop {
            let rest = &self.text[self.at..];
            let Some(quote) = rest.find('"') else {
                self.at = self.text.len();
                return false;
            };
            if text.is_empty() {
                text = Cow::Borrowed(&rest[..quote]);
            } else {
                text.to_mut().push_str(&rest[..quote]);
            }
            self.at += quote + 1;
            if !rest[quote + 1..].starts_with('"') {
                break;
            }
            text.to_mut().push('"');
            self.at += 1;
        }
        let rest = &self.text[self.at..];
        if !(rest.is_empty() || rest.starts_with([',', '\n']) || rest.starts_with("\r\n")) {
            self.at += rest.find('\n').map_or(rest.len(), |end| end + 1);
            return false;
        }
        fields.push(Field { text, quoted: true });
        true
    }

    /// Reads the header, whose names must all be different.
    pub fn read_header(&mut self) -> Result<Vec<String>> {
        let mut fields = Vec::new();
        if self.read(&mut fields) != Some(true) {
            return Err(Error::Header);
        }
        let names: Vec<String> = fields
            .into_iter()
            .map(|field| field.text.into_owned())
            .collect();
        let different: HashSet<&String> = names.iter().collect();
        if different.len() < names.len() {
            return Err(Error::Header);
        }
        Ok(names)
    }
}

pub fn write_text(out: &mut Vec<u8>, text: &str) {
    if !text.is_empty() && !text.contains([',', '"', '\n', '\r']) {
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

pub fn write_table(out: &mut Vec<u8>, table: &Table) {
    for (place, name) in table.names.iter().enumerate() {
        if place > 0 {
            out.push(b',');
        }
        write_text(out, name);
    }
    out.push(b'\n');
    for row in 0..table.rows() {
        for (place, column) in table.columns.iter().enumerate() {
            if place > 0 {
                out.push(b',');
            }
            if column.valid[row] {
                match &column.data {
                    Data::Numbers(numbers) => value::write_number(out, numbers[row], column.kind),
                    Data::Texts(texts) => write_text(out, &texts[row]),
                }
            }
        }
        out.push(b'\n');
    }
}
