//! Reading typed CSV and writing it.

use std::borrow::Cow;
use std::fmt::Write;
use std::rc::Rc;

use crate::date;
use crate::value::{Column, Field, Schema, Table, Text, Type, Value};

struct RawField<'a> {
    text: Cow<'a, str>,
    quoted: bool,
}

/// Splits a CSV text into records.
struct Records<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Records<'a> {
    /// Reads the next record into `fields` and tells whether its quotes are
    /// right, or gives `None` at the end.
    fn next(&mut self, fields: &mut Vec<RawField<'a>>) -> Option<bool> {
        fields.clear();
        while let Some(length) = self.line_end() {
            self.pos += length;
        }
        if self.pos == self.text.len() {
            return None;
        }
        let mut good = true;
        loop {
            let (field, closed) = self.field();
            fields.push(field);
            good &= closed;
            if let Some(length) = self.line_end() {
                self.pos += length;
                return Some(good);
            }
            if self.pos == self.text.len() {
                return Some(good);
            }
            self.pos += 1; // the comma
        }
    }

    fn rest(&self) -> &'a [u8] {
        &self.text.as_bytes()[self.pos..]
    }

    /// The length of the line ending at the current position.
    fn line_end(&self) -> Option<usize> {
        match self.rest() {
            [b'\n', ..] => Some(1),
            [b'\r', b'\n', ..] => Some(2),
            _ => None,
        }
    }

    /// Reads a field up to its comma or line ending, and tells whether its
    /// quotes are right.
    fn field(&mut self) -> (RawField<'a>, bool) {
        if self.rest().first() != Some(&b'"') {
            return (
                RawField {
                    text: self.unquoted().into(),
                    quoted: false,
                },
                true,
            );
        }
        self.pos += 1;
        let mut text = Cow::Borrowed("");
        loop {
            let rest = &self.text[self.pos..];
            let Some(length) = rest.find('"') else {
                self.pos = self.text.len();
                return (RawField { text, quoted: true }, false);
            };
            self.pos += length + 1;
            if self.rest().first() == Some(&b'"') {
                self.pos += 1;
                text.to_mut().push_str(&rest[..=length]);
            } else {
                text += &rest[..length];
                let closed = self.unquoted().is_empty();
                return (RawField { text, quoted: true }, closed);
            }
        }
    }

    fn unquoted(&mut self) -> &'a str {
        let start = self.pos;
        let length = self.rest().iter().position(|b| matches!(b, b',' | b'\n'));
        self.pos = length.map_or(self.text.len(), |length| start + length);
        let text = &self.text[start..self.pos];
        match text.strip_suffix('\r') {
            Some(stripped) if self.rest().starts_with(b"\n") => {
                self.pos -= 1;
                stripped
            }
            _ => text,
        }
    }
}

fn parse_dec(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "00"));
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !is_number(whole) || !is_number(fraction) || fraction.len() > 2 {
        return None;
    }
    let scale = if fraction.len() == 1 { 10 } else { 1 };
    // Negative numbers reach one further, so the count is built below zero.
    let count = whole.bytes().try_fold(0i64, |n, digit| {
        n.checked_mul(10)?.checked_sub(i64::from(digit - b'0'))
    })?;
    let hundredths = fraction.parse::<i64>().ok()? * scale;
    let count = count.checked_mul(100)?.checked_sub(hundredths)?;
    if digits.len() < text.len() {
        Some(count)
    } else {
        count.checked_neg()
    }
}

fn parse_field(field: &RawField, ty: Type) -> Option<Value> {
    if field.text.is_empty() && !field.quoted {
        return Some(Value::Null);
    }
    let text = &*field.text;
    match ty {
        Type::Str => Some(Value::Str(Rc::from(text))),
        // `parse` also takes a leading `+`.
        Type::Int if text.starts_with('+') => None,
        Type::Int => text.parse().ok().map(Value::Int),
        Type::Dec => parse_dec(text).map(Value::Int),
        Type::Date => date::parse(text.as_bytes()).map(Value::Int),
        Type::Bool => text.parse().ok().map(Value::Bool),
        Type::Float => None,
    }
}

/// Reads the records after the header. The second result counts those that do
/// not fit the schema.
pub fn read_csv(text: &str, schema: Schema, required: &[bool]) -> (Table, usize) {
    let mut records = Records { text, pos: 0 };
    let mut fields = Vec::with_capacity(schema.len());
    let mut row = Vec::with_capacity(schema.len());
    let mut columns: Vec<Column> = schema.iter().map(|field| Column::new(field.ty)).collect();
    let mut rows = 0;
    let mut rejected = 0;

    records.next(&mut fields); // the header
    while let Some(good) = records.next(&mut fields) {
        if good && parse_record(&fields, &schema, required, &mut row) {
            for (column, value) in columns.iter_mut().zip(row.drain(..)) {
                column.push(value);
            }
            rows += 1;
        } else {
            rejected += 1;
        }
    }
    (
        Table {
            schema,
            columns: columns.into_iter().map(Rc::new).collect(),
            rows,
        },
        rejected,
    )
}

/// Parses the fields into `row`, and tells whether all fit.
fn parse_record(
    fields: &[RawField],
    schema: &[Field],
    required: &[bool],
    row: &mut Vec<Value>,
) -> bool {
    row.clear();
    if fields.len() != schema.len() {
        return false;
    }
    for ((raw, field), required) in fields.iter().zip(schema).zip(required) {
        match parse_field(raw, field.ty) {
            Some(Value::Null) if *required => return false,
            Some(value) => row.push(value),
            None => return false,
        }
    }
    true
}

pub fn write_csv(table: &Table, out: &mut String) {
    for (index, field) in table.schema.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&field.name);
    }
    out.push('\n');
    for row in 0..table.rows {
        for (index, (column, field)) in table.columns.iter().zip(&table.schema).enumerate() {
            if index > 0 {
                out.push(',');
            }
            match column.get(row) {
                Value::Str(text) => write_text(&text, out),
                value => {
                    write!(out, "{}", Text(field.ty, &value)).expect("a String takes any text")
                }
            }
        }
        out.push('\n');
    }
}

fn write_text(text: &str, out: &mut String) {
    if text.is_empty() || text.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}
