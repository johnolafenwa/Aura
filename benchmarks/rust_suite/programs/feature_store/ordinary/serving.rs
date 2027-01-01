//! Answers requests from the online rows, and keeps what was served.

use crate::column::{Column, Table};
use crate::csv;
use crate::error::{Error, Result};
use crate::keys::KeyIndex;
use crate::online::OnlineRows;
use crate::registry::View;
use crate::service::{self, Found, ReadCounts, Requests};
use crate::state::{self, Record, StoredFile};
use crate::store::{file_path, Store};
use crate::value::Type;
use std::path::Path;

pub struct Served {
    pub requests: usize,
    pub batches: usize,
    pub lookups: usize,
    pub reads: ReadCounts,
}

/// Finds the online row for each request, by the reading rule. Each batch looks up
/// each different key once.
fn look_up(
    view: &View,
    online: Option<&OnlineRows>,
    entities: &Column,
    times: &[i64],
    batch_size: usize,
    served: &mut Served,
) -> Vec<Option<usize>> {
    let mut rows = Vec::with_capacity(times.len());
    let requests: Vec<usize> = (0..times.len()).collect();
    for batch in requests.chunks(batch_size) {
        let mut index = KeyIndex::new(entities.kind);
        let numbers = index.add_column(&entities.take(batch));
        let mut found = Vec::with_capacity(index.len());
        for (&request, &number) in batch.iter().zip(&numbers) {
            if number == found.len() {
                found.push(online.and_then(|online| online.find(entities, request)));
            }
            rows.push(served.reads.read(view, found[number], times[request]));
        }
        served.lookups += index.len();
    }
    rows
}

/// `serve <service> "<file>" to "<file>" batch <n>`
pub fn serve(
    store: &mut Store,
    directory: &Path,
    name: &str,
    file: &str,
    answers_file: &str,
    batch_size: usize,
) -> Result<Served> {
    let registry = &store.state.registry;
    let service = registry.find_service(name).ok_or(Error::Unknown)?;
    let service = registry.services[service].clone();
    let requests = Requests::read(&file_path(directory, file), registry, &service)?;
    let rows = requests.rows();
    let mut served = Served {
        requests: rows,
        batches: rows.div_ceil(batch_size),
        lookups: 0,
        reads: ReadCounts::default(),
    };
    let mut online = Vec::with_capacity(service.uses.len());
    for used in &service.uses {
        online.push(OnlineRows::read(store, used.view)?);
    }
    let mut found = Vec::with_capacity(service.uses.len());
    for (place, (used, online)) in service.uses.iter().zip(&online).enumerate() {
        let view = &registry.views[used.view];
        let entities = requests.entities(place);
        let times = requests.times();
        let online = online.as_ref();
        let rows = look_up(view, online, entities, times, batch_size, &mut served);
        let outputs = used.outputs.iter();
        let columns = match online {
            Some(online) => outputs.map(|&output| online.output(output)).collect(),
            None => Vec::new(),
        };
        found.push(Found { columns, rows });
    }
    let outputs = service::compute_outputs(registry, &service, &found);

    let mut text = Vec::new();
    csv::write_table(&mut text, &requests.with_answers(&service, &outputs));
    std::fs::write(file_path(directory, answers_file), text)?;
    if rows > 0 {
        let times = Column::from_numbers(Type::Time, requests.times().to_vec());
        let mut log = Table {
            names: vec!["time".to_string()],
            columns: vec![times],
        };
        log.names
            .extend(service.schema.iter().map(|(name, _)| name.clone()));
        log.columns.extend(outputs);
        let mut file = StoredFile {
            name: store.file_name(name),
            rows,
            bytes: 0,
        };
        file.bytes = store.write_table(&state::served_path(&file), &log)?;
        store.commit(Record::Serve {
            service: name.to_string(),
            file,
        })?;
    }
    Ok(served)
}

impl Served {
    pub fn line(&self) -> String {
        format!(
            "requests={} batches={} lookups={} hits={} stale={} missing={}",
            self.requests,
            self.batches,
            self.lookups,
            self.reads.hits,
            self.reads.stale,
            self.reads.missing
        )
    }
}
