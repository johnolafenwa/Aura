//! What training and serving have in common: requests, the reading rule and the
//! outputs of a service.

use crate::column::{Column, Table};
use crate::csv::{Parsed, Reader};
use crate::error::{Error, Result};
use crate::evaluate;
use crate::registry::{Registry, Service, View};
use crate::value::Type;
use std::path::Path;

/// The requests of a file, with a column for each of its columns.
pub struct Requests {
    pub table: Table,
    time: usize,
    /// The column with the entity of each view of the service.
    entities: Vec<usize>,
}

impl Requests {
    pub fn read(path: &Path, registry: &Registry, service: &Service) -> Result<Requests> {
        let text = std::fs::read_to_string(path)?;
        let mut reader = Reader::new(&text);
        let names = reader.read_header()?;
        let find = |name: &str| {
            let place = names.iter().position(|other| other == name);
            place.ok_or(Error::Header)
        };
        let mut schema: Vec<(String, Type)> =
            names.iter().map(|name| (name.clone(), Type::Str)).collect();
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

        let mut table = Table::new(&schema);
        let mut fields = Vec::new();
        let mut number = 0;
        while let Some(good) = reader.read(&mut fields) {
            number += 1;
            if !good || fields.len() != names.len() {
                return Err(Error::Row(number));
            }
            for (place, field) in fields.iter().enumerate() {
                let value = match field.parse(schema[place].1) {
                    Parsed::Value(value) => Some(value),
                    Parsed::Null if !required[place] => None,
                    _ => return Err(Error::Row(number)),
                };
                table.columns[place].push(value);
            }
        }
        Ok(Requests {
            table,
            time,
            entities,
        })
    }

    pub fn rows(&self) -> usize {
        self.table.rows()
    }

    pub fn times(&self) -> &[i64] {
        self.table.columns[self.time].numbers()
    }

    /// The entities that the requests ask for in one of the service's views.
    pub fn entities(&self, used: usize) -> &Column {
        &self.table.columns[self.entities[used]]
    }

    /// The requests with their answers.
    pub fn with_answers(&self, service: &Service, answers: &[Column]) -> Table {
        let mut table = self.table.clone();
        for ((name, _), column) in service.schema.iter().zip(answers) {
            table.names.push(name.clone());
            table.columns.push(column.clone());
        }
        table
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
    /// The reading rule: takes the row that an entity has at `time`, or `None` when it
    /// must not be used. `found` is a row and its boundary.
    pub fn read(&mut self, view: &View, found: Option<(usize, i64)>, time: i64) -> Option<usize> {
        match found {
            Some((row, boundary)) if boundary + view.delay <= time => {
                if time - boundary > view.ttl {
                    self.stale += 1;
                    return None;
                }
                self.hits += 1;
                Some(row)
            }
            _ => {
                self.missing += 1;
                None
            }
        }
    }
}

/// The rows that answer some requests for one view.
pub struct Found<'a> {
    /// The columns of the chosen outputs, or none when there is no row.
    pub columns: Vec<&'a Column>,
    pub rows: Vec<Option<usize>>,
}

/// Takes the chosen outputs from the rows that were found, and computes the derived
/// values of the service.
pub fn compute_outputs(registry: &Registry, service: &Service, found: &[Found]) -> Vec<Column> {
    let rows = found.first().map_or(0, |found| found.rows.len());
    let mut outputs: Vec<Column> = Vec::with_capacity(service.schema.len());
    for (used, found) in service.uses.iter().zip(found) {
        for (place, &output) in used.outputs.iter().enumerate() {
            let output = &registry.views[used.view].outputs[output];
            let mut column = match found.columns.get(place) {
                Some(column) => column.take_found(&found.rows),
                None => Column::repeat(output.kind, None, rows),
            };
            // A value of a row is null only when it has no default.
            column.fill_nulls(output.default.as_ref());
            outputs.push(column);
        }
    }
    for derived in &service.derives {
        let inputs: Vec<&Column> = outputs.iter().collect();
        let mut column = evaluate::evaluate(&derived.expr, &inputs, rows).into_owned();
        column.fill_nulls(derived.default.as_ref());
        outputs.push(column);
    }
    outputs
}
