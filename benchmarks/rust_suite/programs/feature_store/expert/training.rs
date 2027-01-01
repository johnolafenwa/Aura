//! Builds training sets: each request sees the rows that could be read at its time.

use crate::colfile::{self, Rows};
use crate::column::NO_ROW;
use crate::error::{Error, Result};
use crate::evaluate::choose_rows;
use crate::keys::{order_by_key, Ordered};
use crate::offline::Files;
use crate::registry::Use;
use crate::service::{self, Found, ReadCounts, Requests};
use crate::store::{file_path, Store};
use std::path::Path;

pub struct Trained {
    pub rows: usize,
    pub reads: ReadCounts,
    pub ahead: usize,
    /// The size of the columnar file.
    pub bytes: usize,
}

/// The rows of a view.
struct History {
    files: Files,
    /// The rows by entity and time.
    order: Ordered,
}

impl History {
    fn read(store: &Store, used: &Use) -> Result<History> {
        let view = &store.state.registry.views[used.view];
        let parts = store.state.views[used.view].parts.values().flatten();
        let files = Files::open(store, view, parts)?;
        let (keys, times) = (files.read_column(0)?, files.read_column(1)?);
        let all: Vec<u32> = (0..times.len() as u32).collect();
        let order = order_by_key(&keys.numbers, keys.kind, &times.numbers, &all);
        Ok(History { files, order })
    }

    /// Reads the outputs that a service uses, only for the rows that were found.
    fn take_found(&self, used: &Use, mut rows: Vec<u32>) -> Result<Found> {
        let mut is_found = vec![false; self.order.rows.len()];
        for &row in rows.iter().filter(|&&row| row != NO_ROW) {
            is_found[row as usize] = true;
        }
        let read = choose_rows(is_found.len(), |row| is_found[row]);
        let mut places = vec![NO_ROW; is_found.len()];
        for (place, &row) in read.iter().enumerate() {
            places[row as usize] = place as u32;
        }
        for row in &mut rows {
            *row = places.get(*row as usize).copied().unwrap_or(NO_ROW);
        }
        let outputs = used.outputs.iter();
        let columns = outputs.map(|&output| self.files.read_rows(output + 2, &read));
        Ok(Found {
            columns: columns.collect::<Result<_>>()?,
            rows,
            known_rows: read.len(),
        })
    }

    /// The newest row of an entity with a boundary up to `time`, and the boundary.
    fn find(&self, entity: i64, time: i64) -> Option<(u32, i64)> {
        let order = &self.order;
        let entity = order.ranks.find(entity)?;
        let start = order.starts[entity] as usize;
        let times = &order.times[start..order.starts[entity + 1] as usize];
        let newest = times
            .partition_point(|&other| other <= time)
            .checked_sub(1)?;
        Some((order.rows[start + newest], times[newest]))
    }
}

/// `training <service> "<file>" to "<name>"`
pub fn train(
    store: &Store,
    directory: &Path,
    service: &str,
    file: &str,
    name: &str,
) -> Result<Trained> {
    let registry = &store.state.registry;
    let service = registry.find_service(service).ok_or(Error::Unknown)?;
    let service = &registry.services[service];
    let requests = Requests::read(&file_path(directory, file), registry, service)?;
    let times = requests.times();

    let histories = service
        .uses
        .iter()
        .map(|used| History::read(store, used))
        .collect::<Result<Vec<_>>>()?;
    let mut reads = ReadCounts::default();
    let mut ahead = 0;
    let mut found = Vec::new();
    for (place, (used, history)) in service.uses.iter().zip(histories).enumerate() {
        let view = &registry.views[used.view];
        let boundary = store.state.views[used.view].boundary;
        let entities = requests.entities(place);
        let rows = entities.numbers.iter().zip(times).map(|(&entity, &time)| {
            ahead += usize::from(boundary < 0 || time >= boundary + view.every);
            let row = history.find(entity, time - view.delay);
            reads.read(view, row, time)
        });
        let rows = rows.collect();
        found.push(history.take_found(used, rows)?);
    }
    let outputs = service::compute_outputs(registry, service, &found);

    let text = requests.write_answers(service, &found, &outputs);
    store.write_named(directory, &format!("{name}.csv"), &text)?;
    let (schema, columns) = requests.with_answers(service, &outputs);
    let bytes = colfile::write_table(&schema, &columns, Rows::All(requests.rows()));
    store.write_named(directory, &format!("{name}.col"), &bytes)?;
    Ok(Trained {
        rows: requests.rows(),
        reads,
        ahead,
        bytes: bytes.len(),
    })
}

impl Trained {
    pub fn line(&self) -> String {
        format!(
            "rows={} hits={} stale={} missing={} ahead={} bytes={}",
            self.rows,
            self.reads.hits,
            self.reads.stale,
            self.reads.missing,
            self.ahead,
            self.bytes
        )
    }
}
