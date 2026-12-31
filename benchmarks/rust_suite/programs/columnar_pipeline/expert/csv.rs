//! Reading typed CSV and writing it.
//!
//! `csv_batch` finds the fields of many records at once, and then each column
//! parses its fields in one loop. A record that is not plain, for whatever
//! reason, is read by slower code here that knows all the rules.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use crate::csv_batch::{Batch, Number, BATCH_ROWS, PADDING};
use crate::date;
use crate::error::{Error, Result};
use crate::eval::BLOCK_ROWS;
use crate::format::{push_date, push_dec, push_float, push_int};
use crate::value::{Arena, Column, Data, Field, Rows, Schema, Table, Texts, Type, Values, Vector};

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
            let Some(length) = memchr::memchr(b'"', rest.as_bytes()) else {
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
        let length = memchr::memchr2(b',', b'\n', self.rest());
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

pub fn parse_int(text: &str) -> Option<i64> {
    // `parse` also takes a leading `+`.
    if text.starts_with('+') {
        None
    } else {
        text.parse().ok()
    }
}

pub fn parse_dec(text: &str) -> Option<i64> {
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

/// The values of one column. The vectors have no length until the end, and the
/// rows that are written count only when their record fits.
struct ColumnParser<'a> {
    ty: Type,
    required: bool,
    ints: Vec<i64>,
    bools: Vec<u8>,
    texts: Vec<&'a str>,
    /// 1 for a value and 0 for a null, unless the column is required.
    valid: Vec<u8>,
}

impl<'a> ColumnParser<'a> {
    fn new(field: &Field, required: bool) -> Self {
        ColumnParser {
            ty: field.ty,
            required,
            ints: Vec::new(),
            bools: Vec::new(),
            texts: Vec::new(),
            valid: Vec::new(),
        }
    }

    /// Makes room for more rows after the first `rows`.
    ///
    /// # Safety
    /// The first `rows` rows must be written.
    unsafe fn grow(&mut self, rows: usize, more: usize) {
        fn grow_one<T>(values: &mut Vec<T>, rows: usize, more: usize) {
            // SAFETY: the caller of `grow` keeps the promise.
            unsafe { values.set_len(rows) };
            values.reserve_exact(more);
        }
        match self.ty {
            Type::Str => grow_one(&mut self.texts, rows, more),
            Type::Bool => grow_one(&mut self.bools, rows, more),
            _ => grow_one(&mut self.ints, rows, more),
        }
        if !self.required {
            grow_one(&mut self.valid, rows, more);
        }
    }

    /// Parses the fields of a batch and writes them to the rows from `first`
    /// on. Clears `fits` for a field that does not fit.
    ///
    /// # Safety
    /// `grow` must have made room for the rows.
    unsafe fn read(
        &mut self,
        first: usize,
        batch: &Batch<'a>,
        column: usize,
        fits: &mut [u8],
        arena: &'a Arena,
    ) {
        // SAFETY: there is room for the rows.
        unsafe {
            let valid = (!self.required).then(|| self.valid.as_mut_ptr().add(first));
            let ints = self.ints.as_mut_ptr().wrapping_add(first);
            match self.ty {
                Type::Int => batch.read_numbers(column, fits, valid, ints, Number::Int),
                Type::Dec => batch.read_numbers(column, fits, valid, ints, Number::Dec),
                Type::Date => {
                    // The bytes of the last date, which often repeats.
                    let last = Cell::new((*b"1970-01-01", 0));
                    batch.read(column, fits, valid, ints, |field| {
                        field.without_quotes().date(&last)
                    });
                }
                Type::Bool => {
                    let bools = self.bools.as_mut_ptr().add(first);
                    batch.read(column, fits, valid, bools, |field| {
                        field.without_quotes().bool()
                    });
                }
                Type::Str => {
                    let texts = self.texts.as_mut_ptr().add(first);
                    batch.read(column, fits, valid, texts, |field| {
                        (field.text(arena), true)
                    });
                }
                Type::Float => fits.fill(0),
            }
        }
    }

    /// Moves the rows of a batch together, of which only some runs fit.
    ///
    /// # Safety
    /// `read` must have written the rows from `first` on.
    unsafe fn compact(&mut self, first: usize, runs: &[Range<usize>]) {
        /// # Safety
        /// There must be a value for each row of the runs.
        unsafe fn compact_one<T: Copy>(values: *mut T, runs: &[Range<usize>]) {
            let mut to = 0;
            for run in runs {
                // SAFETY: both ranges are among the values.
                unsafe { values.add(to).copy_from(values.add(run.start), run.len()) };
                to += run.len();
            }
        }
        // SAFETY: the caller keeps the promise.
        unsafe {
            match self.ty {
                Type::Str => compact_one(self.texts.as_mut_ptr().add(first), runs),
                Type::Bool => compact_one(self.bools.as_mut_ptr().add(first), runs),
                _ => compact_one(self.ints.as_mut_ptr().add(first), runs),
            }
            if !self.required {
                compact_one(self.valid.as_mut_ptr().add(first), runs);
            }
        }
    }

    /// Parses a field that is already cut out and writes it to a row, or gives
    /// false.
    ///
    /// # Safety
    /// `grow` must have made room for the row.
    unsafe fn write_field(&mut self, row: usize, field: &RawField<'a>, arena: &'a Arena) -> bool {
        let is_null = field.text.is_empty() && !field.quoted;
        if is_null && self.required {
            return false;
        }
        let text = match &field.text {
            Cow::Borrowed(text) => text,
            Cow::Owned(text) => arena.concat(&[text]),
        };
        let int = match self.ty {
            _ if is_null => Some(0),
            Type::Str => Some(0),
            Type::Bool => text.parse::<bool>().ok().map(i64::from),
            Type::Int => parse_int(text),
            Type::Dec => parse_dec(text),
            Type::Date => date::parse(text.as_bytes()),
            Type::Float => None,
        };
        let Some(int) = int else { return false };
        // SAFETY: there is room for the row.
        unsafe {
            if !self.required {
                self.valid.as_mut_ptr().add(row).write(u8::from(!is_null));
            }
            match self.ty {
                Type::Str => self.texts.as_mut_ptr().add(row).write(text),
                Type::Bool => self.bools.as_mut_ptr().add(row).write(int as u8),
                _ => self.ints.as_mut_ptr().add(row).write(int),
            }
        }
        true
    }

    /// # Safety
    /// The first `rows` rows must be written.
    unsafe fn finish(mut self, rows: usize, arena: &Rc<Arena>) -> Column {
        // SAFETY: the caller keeps the promise.
        unsafe { self.grow(rows, 0) };
        let data = match self.ty {
            Type::Str => {
                // SAFETY: all texts are parts of the file or were made in the
                // arena, which holds both.
                Data::Str(unsafe { Texts::new(self.texts, vec![arena.clone()]) })
            }
            Type::Bool => Data::Bool(self.bools),
            _ => Data::Int(self.ints),
        };
        Column::new(data, (!self.required).then_some(self.valid))
    }
}

/// Reads the records after the header. The second result counts those that do
/// not fit the schema.
pub fn read_csv(mut bytes: Vec<u8>, schema: Schema, required: &[bool]) -> Result<(Table, usize)> {
    let text_len = bytes.len();
    if !bytes.is_ascii() {
        std::str::from_utf8(&bytes).map_err(|_| Error::Io)?;
    }
    bytes.resize(text_len + PADDING, 0);
    let arena = Rc::new(Arena::from_bytes(bytes));
    let bytes = arena.first_block();
    // SAFETY: this was checked above.
    let text = unsafe { std::str::from_utf8_unchecked(&bytes[..text_len]) };

    let mut records = Records { text, pos: 0 };
    let mut fields = Vec::with_capacity(schema.len());
    records.next(&mut fields); // the header

    let mut columns: Vec<ColumnParser> = schema
        .iter()
        .zip(required)
        .map(|(field, required)| ColumnParser::new(field, *required))
        .collect();
    let mut batch = Batch::new(bytes, text_len, schema.len());
    let mut fits = [1u8; BATCH_ROWS];
    let mut runs = Vec::new();
    let first_record = records.pos;
    let mut rows = 0;
    let mut room = 0;
    let mut rejected = 0;
    loop {
        if room - rows <= BATCH_ROWS {
            // Guess from the records so far, and at first from the header.
            let used = (records.pos - first_record).max(first_record).max(1);
            let more = (text_len - records.pos) as u128 * rows.max(1) as u128 / used as u128;
            let more = more as usize + more as usize / 32 + 2 * BATCH_ROWS;
            // SAFETY: all rows so far are written.
            columns
                .iter_mut()
                .for_each(|column| unsafe { column.grow(rows, more) });
            room = rows + more;
        }

        let found = batch.find(records.pos);
        if found > 0 {
            let fits = &mut fits[..found];
            fits.fill(1);
            for (index, column) in columns.iter_mut().enumerate() {
                // SAFETY: there is room for a whole batch.
                unsafe { column.read(rows, &batch, index, fits, &arena) };
            }
            let mut kept = found;
            if fits.contains(&0) {
                runs.clear();
                let mut start = 0;
                for run in fits.split(|fits| *fits == 0) {
                    runs.push(start..start + run.len());
                    start += run.len() + 1;
                }
                kept = runs.iter().map(Range::len).sum();
                // SAFETY: the batch is written.
                columns
                    .iter_mut()
                    .for_each(|column| unsafe { column.compact(rows, &runs) });
            }
            rows += kept;
            rejected += found - kept;
            records.pos = batch.end();
        }
        if found == BATCH_ROWS {
            continue;
        }

        // The next record is not plain, or the text ends.
        let Some(good) = records.next(&mut fields) else {
            break;
        };
        let mut pairs = columns.iter_mut().zip(&fields);
        // SAFETY: there is room for more than a batch.
        if good
            && fields.len() == schema.len()
            && pairs.all(|(column, field)| unsafe { column.write_field(rows, field, &arena) })
        {
            rows += 1;
        } else {
            rejected += 1;
        }
    }
    // SAFETY: all rows are written.
    let columns = columns
        .into_iter()
        .map(|column| unsafe { column.finish(rows, &arena) })
        .collect();
    Ok((
        Table {
            schema,
            columns,
            rows,
        },
        rejected,
    ))
}

pub fn write_csv(table: &Table, out: &mut Vec<u8>) {
    for (index, field) in table.schema.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(field.name.as_bytes());
    }
    out.push(b'\n');
    for start in (0..table.rows).step_by(BLOCK_ROWS) {
        let count = BLOCK_ROWS.min(table.rows - start);
        let rows = Rows::Range { start, count };
        let vectors: Vec<Vector> = table
            .columns
            .iter()
            .map(|column| column.read(rows))
            .collect();
        for row in 0..count {
            for (vector, field) in vectors.iter().zip(&table.schema) {
                if vector.is_valid(row) {
                    write_value(vector, field, row, out);
                }
                out.push(b',');
            }
            // The last comma is the end of the line.
            *out.last_mut().expect("a table has columns") = b'\n';
        }
    }
}

fn write_value(vector: &Vector, field: &Field, row: usize, out: &mut Vec<u8>) {
    match &vector.values {
        Values::Int(values) => match field.ty {
            Type::Dec => push_dec(out, values.get(row)),
            Type::Date => push_date(out, values.get(row)),
            _ => push_int(out, values.get(row)),
        },
        Values::Bool(values) => {
            out.extend_from_slice(if values.get(row) != 0 {
                b"true"
            } else {
                b"false"
            });
        }
        Values::Float(values) => push_float(out, values.get(row)),
        Values::Str(values) => write_text(values.get(row), out),
    }
}

fn write_text(text: &str, out: &mut Vec<u8>) {
    let is_special = |byte: u8| matches!(byte, b',' | b'"' | b'\n' | b'\r');
    if !text.is_empty() && !text.bytes().any(is_special) {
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
