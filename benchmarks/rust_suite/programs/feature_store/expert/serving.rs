//! Answers requests from the online rows, and keeps what was served.

use crate::colfile::Rows;
use crate::column::{Column, Schema, NO_ROW};
use crate::error::{Error, Result};
use crate::keys::Ranks;
use crate::online;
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
    online: Option<Vec<Column>>,
    entities: &Column,
    times: &[i64],
    batch_size: usize,
    served: &mut Served,
) -> Found {
    // All keys are looked up before the first batch.
    let keys = Ranks::new(&entities.numbers, entities.kind);
    let mut found = vec![NO_ROW; keys.keys.len()];
    let mut boundaries = Vec::new();
    let mut columns = Vec::new();
    if let Some(mut online) = online {
        columns = online.split_off(2);
        for (row, &entity) in online[0].numbers.iter().enumerate().rev() {
            if let Some(key) = keys.find(entity) {
                found[key] = row as u32;
            }
        }
        boundaries = std::mem::take(&mut online[1].numbers);
    }
    // The batch, counted from 1, that a key was in last.
    let mut batch_of = vec![0u32; keys.keys.len()];
    let mut rows = Vec::with_capacity(times.len());
    let requests = entities
        .numbers
        .chunks(batch_size)
        .zip(times.chunks(batch_size));
    for (batch, (entities, times)) in (1..).zip(requests) {
        for (&entity, &time) in entities.iter().zip(times) {
            let key = keys.rank(entity) as usize;
            served.lookups += usize::from(batch_of[key] != batch);
            batch_of[key] = batch;
            let row = found[key];
            let boundary = boundaries.get(row as usize);
            let found = boundary.map(|&boundary| (row, boundary));
            rows.push(served.reads.read(view, found, time));
        }
    }
    Found {
        columns,
        rows,
        known_rows: boundaries.len(),
    }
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
        let outputs = used.outputs.iter().map(|&output| output + 2);
        let places: Vec<usize> = [0, 1].into_iter().chain(outputs).collect();
        online.push(online::read(store, used.view, &places)?);
    }
    let mut found = Vec::with_capacity(service.uses.len());
    for (place, (used, online)) in service.uses.iter().zip(online).enumerate() {
        let view = &registry.views[used.view];
        let entities = requests.entities(place);
        let times = requests.times();
        found.push(look_up(
            view,
            online,
            entities,
            times,
            batch_size,
            &mut served,
        ));
    }
    let outputs = service::compute_outputs(registry, &service, &found);

    let text = requests.write_answers(&service, &found, &outputs);
    store.write_named(directory, answers_file, &text)?;
    if rows > 0 {
        let times = Column::from_numbers(Type::Time, requests.times().to_vec());
        let mut schema: Schema = vec![("time".to_string(), Type::Time)];
        schema.extend(service.schema.iter().cloned());
        let mut columns = vec![&times];
        columns.extend(&outputs);
        let mut file = StoredFile {
            name: store.file_name(name),
            rows,
            bytes: 0,
        };
        let path = state::served_path(&file);
        file.bytes = store.write_table(&path, &schema, &columns, Rows::All(rows))?;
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
