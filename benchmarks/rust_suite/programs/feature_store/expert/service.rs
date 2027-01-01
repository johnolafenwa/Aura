//! What training and serving have in common: requests, the reading rule and the
//! outputs of a service.

use crate::column::{number_of, Column, Schema, NO_ROW};
use crate::csv::{self, Parsed, Reader};
use crate::error::{Error, Result};
use crate::evaluate;
use crate::registry::{Registry, Service, View};
use crate::value::Type;
use std::path::Path;

/// The requests of a file, with a column for each of its columns.
pub struct Requests {
    schema: Schema,
    columns: Vec<Column>,
    time: usize,
    /// The column with the entity of each view of the service.
    entities: Vec<usize>,
}

impl Requests {
    pub fn read(path: &Path, registry: &Registry, service: &Service) -> Result<Requests> {
        let text = csv::read_file(path)?;
        let mut reader = Reader::new(&text);
        let names = reader.read_header()?;
        let find = |name: &str| {
            let place = names.iter().position(|other| other == name);
            place.ok_or(Error::Header)
        };
        let mut schema: Schema = names.iter().map(|name| (name.clone(), Type::Str)).collect();
        let mut required = vec![false; names.len()];
        let mut entities = Vec::new();
        for used in &service.uses {
            let view = &registry.views[used.view];
            let entity = find(&view.entity)?;
            schema[entity].1 = view.entity_kind;
            required[entity] = true;
            entities.push(entity);
        }
        // The time comes last: an entity of this name has the same column.
        let time = find("time")?;
        schema[time].1 = Type::Time;
        required[time] = true;

        let mut columns: Vec<Column> = schema.iter().map(|&(_, kind)| Column::new(kind)).collect();
        let mut fields = Vec::new();
        let mut number = 0;
        while let Some(good) = reader.read(&mut fields) {
            number += 1;
            if !good || fields.len() != names.len() {
                return Err(Error::Row(number));
            }
            for ((column, &field), &required) in columns.iter_mut().zip(&fields).zip(&required) {
                match reader.parse(field, column.kind) {
                    Parsed::Value(value) => column.push(Some(value)),
                    Parsed::Null if !required => column.push(None),
                    _ => return Err(Error::Row(number)),
                }
            }
        }
        Ok(Requests {
            schema,
            columns,
            time,
            entities,
        })
    }

    pub fn rows(&self) -> usize {
        self.columns[self.time].len()
    }

    pub fn times(&self) -> &[i64] {
        &self.columns[self.time].numbers
    }

    /// The entities that the requests ask for in one of the service's views.
    pub fn entities(&self, used: usize) -> &Column {
        &self.columns[self.entities[used]]
    }

    /// The names, types and columns of the requests with their answers.
    pub fn with_answers<'a>(
        &'a self,
        service: &Service,
        answers: &'a [Column],
    ) -> (Schema, Vec<&'a Column>) {
        let schema = self.schema.iter().chain(&service.schema).cloned();
        (
            schema.collect(),
            self.columns.iter().chain(answers).collect(),
        )
    }

    /// Writes the requests with their answers as CSV.
    pub fn write_answers(&self, service: &Service, found: &[Found], answers: &[Column]) -> Vec<u8> {
        let rows = self.rows();
        let (schema, all) = self.with_answers(service, answers);
        let mut out = Vec::with_capacity(rows * all.len() * 9 + 1024);
        csv::write_header(&mut out, schema.iter().map(|(name, _)| name));
        let (requests, mut answers) = all.split_at(self.columns.len());
        let mut parts: Vec<Part> = Vec::new();
        for (found, used) in found.iter().zip(&service.uses) {
            let (columns, rest) = answers.split_at(used.outputs.len());
            parts.push(Part::new(columns, found));
            answers = rest;
        }
        for row in 0..rows {
            csv::write_row(&mut out, requests, row);
            for part in &mut parts {
                part.write(&mut out, row);
            }
            csv::write_row(&mut out, answers, row);
            csv::end_row(&mut out);
        }
        out
    }
}

/// The answers from one view. Requests that got the same row have the same text.
struct Part<'a> {
    columns: &'a [&'a Column],
    rows: &'a [u32],
    /// For each row of the view, and first for no row, the place of its text. It is
    /// empty when nearly every request has a row of its own.
    places: Vec<(usize, usize)>,
    text: Vec<u8>,
}

impl<'a> Part<'a> {
    fn new(columns: &'a [&'a Column], found: &'a Found) -> Self {
        let is_shared = found.known_rows < found.rows.len() * 2;
        Part {
            columns,
            rows: &found.rows,
            places: vec![(0, 0); if is_shared { found.known_rows + 1 } else { 0 }],
            text: Vec::new(),
        }
    }

    #[inline]
    fn write(&mut self, out: &mut Vec<u8>, request: usize) {
        // No row has the largest number, which becomes 0.
        let place = self.rows[request].wrapping_add(1) as usize;
        let Some(place) = self.places.get_mut(place) else {
            return csv::write_row(out, self.columns, request);
        };
        if place.0 == place.1 {
            let start = self.text.len();
            csv::write_row(&mut self.text, self.columns, request);
            *place = (start, self.text.len());
        }
        out.extend_from_slice(&self.text[place.0..place.1]);
    }
}

/// How many pairs of a request and a view had a row, an old one or none.
#[derive(Default)]
pub struct ReadCounts {
    pub hits: usize,
    pub stale: usize,
    pub missing: usize,
}

impl ReadCounts {
    /// The reading rule: takes the row that an entity has at `time`, or `NO_ROW` when it
    /// must not be used. `found` is a row and its boundary.
    #[inline]
    pub fn read(&mut self, view: &View, found: Option<(u32, i64)>, time: i64) -> u32 {
        match found {
            Some((row, boundary)) if boundary + view.delay <= time => {
                if time - boundary > view.ttl {
                    self.stale += 1;
                    return NO_ROW;
                }
                self.hits += 1;
                row
            }
            _ => {
                self.missing += 1;
                NO_ROW
            }
        }
    }
}

/// The rows that answer some requests for one view.
pub struct Found {
    /// The columns of the chosen outputs, or none when the view has no rows.
    pub columns: Vec<Column>,
    /// The row for each request, or `NO_ROW`.
    pub rows: Vec<u32>,
    /// The number of rows in the columns.
    pub known_rows: usize,
}

/// Takes the chosen outputs from the rows that were found, and computes the derived
/// values of the service.
pub fn compute_outputs(registry: &Registry, service: &Service, found: &[Found]) -> Vec<Column> {
    let rows = found.first().map_or(0, |found| found.rows.len());
    let mut outputs: Vec<Column> = Vec::with_capacity(service.schema.len());
    for (used, found) in service.uses.iter().zip(found) {
        for (place, &output) in used.outputs.iter().enumerate() {
            let output = &registry.views[used.view].outputs[output];
            // A value of a row is null only when it has no default.
            let default = output.default.as_ref().map(number_of);
            outputs.push(match found.columns.get(place) {
                Some(column) => column.take_or(&found.rows, default),
                None => Column::repeat(output.kind, default, rows),
            });
        }
    }
    for derived in &service.derives {
        let inputs: Vec<&Column> = outputs.iter().collect();
        let mut column = evaluate::evaluate(&derived.expr, &inputs, rows);
        column.fill_nulls(derived.default.as_ref().map(number_of));
        outputs.push(column);
    }
    outputs
}
