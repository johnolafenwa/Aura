//! Builds training sets: each request sees the rows that could be read at its time.

use crate::colfile;
use crate::column::Column;
use crate::csv;
use crate::error::{Error, Result};
use crate::keys::{order_by_key, KeyIndex, Ordered};
use crate::offline::view_name;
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

/// The rows of a view with the outputs that a service uses, by entity and time.
struct History {
    /// The entity, the time and the chosen outputs.
    columns: Vec<Column>,
    index: KeyIndex,
    /// The rows of the entity with number `k` are those from `starts[k]` up to
    /// `starts[k + 1]`.
    starts: Vec<usize>,
}

impl History {
    fn read(store: &Store, used: &Use) -> Result<History> {
        let view = &store.state.registry.views[used.view];
        let schema = view.schema();
        let chosen = used.outputs.iter().map(|&output| output + 2);
        let places: Vec<usize> = [0, 1].into_iter().chain(chosen).collect();
        let mut columns: Vec<Column> = places
            .iter()
            .map(|&place| Column::new(schema[place].1))
            .collect();
        for file in store.state.views[used.view].parts.values().flatten() {
            let part = store.open_part(&view_name(view), file)?;
            for (column, &place) in columns.iter_mut().zip(&places) {
                column.append(part.read_column(place)?);
            }
        }
        let Ordered { rows, starts } = order_by_key(&columns[0], columns[1].numbers());
        let columns: Vec<Column> = columns.iter().map(|column| column.take(&rows)).collect();
        // The entities come in ascending order, so their numbers are those of `starts`.
        let mut index = KeyIndex::new(columns[0].kind);
        index.add_column(&columns[0]);
        Ok(History {
            columns,
            index,
            starts,
        })
    }

    /// The newest row of an entity with a boundary up to `time`, and the boundary.
    fn find(&self, entities: &Column, request: usize, time: i64) -> Option<(usize, i64)> {
        let entity = self.index.find(entities, request)?;
        let start = self.starts[entity];
        let times = &self.columns[1].numbers()[start..self.starts[entity + 1]];
        let newest = times
            .partition_point(|&other| other <= time)
            .checked_sub(1)?;
        Some((start + newest, times[newest]))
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
    for (place, (used, history)) in service.uses.iter().zip(&histories).enumerate() {
        let view = &registry.views[used.view];
        let boundary = store.state.views[used.view].boundary;
        let entities = requests.entities(place);
        let rows = times.iter().enumerate().map(|(request, &time)| {
            ahead += usize::from(boundary < 0 || time >= boundary + view.every);
            let row = history.find(entities, request, time - view.delay);
            reads.read(view, row, time)
        });
        let rows = rows.collect();
        let columns = history.columns[2..].iter().collect();
        found.push(Found { columns, rows });
    }
    let outputs = service::compute_outputs(registry, service, &found);

    let answers = requests.with_answers(service, &outputs);
    let mut text = Vec::new();
    csv::write_table(&mut text, &answers);
    std::fs::write(file_path(directory, &format!("{name}.csv")), text)?;
    let bytes = colfile::write_table(&answers);
    std::fs::write(file_path(directory, &format!("{name}.col")), &bytes)?;
    Ok(Trained {
        rows: answers.rows(),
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
