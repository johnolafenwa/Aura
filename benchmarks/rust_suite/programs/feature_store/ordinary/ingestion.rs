//! Stores batches of events.

use crate::calendar;
use crate::column::Table;
use crate::csv::{Field, Parsed, Reader};
use crate::error::{Error, Result};
use crate::keys::KeyIndex;
use crate::registry::Source;
use crate::state::{self, Batch, Record, StoredFile};
use crate::store::{file_path, Store};
use crate::value::Value;
use std::path::Path;

const MOST_EVENTS: usize = 4_000_000;

pub struct Counts {
    pub records: usize,
    pub stored: usize,
    pub rejected: usize,
    pub duplicate: usize,
    pub late: usize,
    pub watermark: i64,
}

impl Counts {
    pub fn line(&self) -> String {
        format!(
            "rows={} stored={} rejected={} duplicate={} late={} watermark={}",
            self.records,
            self.stored,
            self.rejected,
            self.duplicate,
            self.late,
            calendar::time_or_dash(Some(self.watermark))
        )
    }
}

/// Reads the keys that a source has stored.
fn read_keys(store: &Store, source: usize, key: usize) -> Result<KeyIndex> {
    let mut keys = KeyIndex::new(store.state.registry.sources[source].columns[key].kind);
    for batch in &store.state.sources[source].batches {
        if batch.file.rows > 0 {
            let file = store.open_table(&state::event_path(&batch.file))?;
            keys.add_column(&file.read_column(key)?);
        }
    }
    Ok(keys)
}

/// Reads the values of a record, or gives `None` when it is rejected.
fn read_values(source: &Source, places: &[usize], fields: &[Field]) -> Option<Vec<Option<Value>>> {
    let columns = source.columns.iter().zip(places);
    columns
        .map(|(column, &place)| match fields[place].parse(column.kind) {
            Parsed::Bad => None,
            Parsed::Null if column.required => None,
            Parsed::Null => Some(None),
            Parsed::Value(value) => Some(Some(value)),
        })
        .collect()
}

/// Reads a batch into a table, and adds its keys to those of the source.
fn read_batch(
    source: &Source,
    text: &str,
    watermark: i64,
    load_keys: impl FnOnce() -> Result<Option<KeyIndex>>,
) -> Result<(Table, Counts, Option<KeyIndex>)> {
    let mut reader = Reader::new(text);
    let header = reader.read_header()?;
    let places = source
        .columns
        .iter()
        .map(|column| header.iter().position(|name| *name == column.name))
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Header)?;
    let mut keys = load_keys()?;

    let mut counts = Counts {
        records: 0,
        stored: 0,
        rejected: 0,
        duplicate: 0,
        late: 0,
        watermark,
    };
    let mut table = Table::new(&source.schema());
    let mut fields = Vec::new();
    while let Some(good) = reader.read(&mut fields) {
        counts.records += 1;
        let values = if good && fields.len() == header.len() {
            read_values(source, &places, &fields)
        } else {
            None
        };
        let Some(values) = values else {
            counts.rejected += 1;
            continue;
        };
        if let (Some(keys), Some(key)) = (&mut keys, source.key) {
            let key = values[key].as_ref().expect("a key is required");
            if !keys.insert(key) {
                counts.duplicate += 1;
                continue;
            }
        }
        let Some(Value::Number(time)) = values[source.time()] else {
            panic!("a time is required");
        };
        let late = watermark >= 0 && time < watermark - source.late;
        if late {
            counts.late += 1;
        } else {
            counts.watermark = counts.watermark.max(time);
        }
        counts.stored += 1;
        let late = Some(Value::Number(i64::from(late)));
        for (column, value) in table
            .columns
            .iter_mut()
            .zip(values.into_iter().chain([late]))
        {
            column.push(value);
        }
    }
    Ok((table, counts, keys))
}

/// `ingest <source> "<file>"`
pub fn ingest(store: &mut Store, directory: &Path, name: &str, file: &str) -> Result<Counts> {
    let registry = &store.state.registry;
    let place = registry.find_source(name).ok_or(Error::Unknown)?;
    let source = registry.sources[place].clone();
    let state = &store.state.sources[place];
    if state.batches.iter().any(|batch| batch.name == file) {
        return Err(Error::Duplicate);
    }
    let (events, watermark) = (state.events(), state.watermark);
    let text = std::fs::read_to_string(file_path(directory, file))?;

    // The keys stay out of the store until the batch is in it, so a batch that
    // fails leaves none behind.
    if store.keys.len() <= place {
        store.keys.resize_with(place + 1, || None);
    }
    let known = store.keys[place].take();
    let load_keys = || match (known, source.key) {
        (None, Some(key)) => read_keys(store, place, key).map(Some),
        (known, _) => Ok(known),
    };
    let (table, counts, keys) = read_batch(&source, &text, watermark, load_keys)?;
    if events + counts.stored > MOST_EVENTS {
        return Err(Error::Full);
    }

    let mut file_of_batch = StoredFile::default();
    if counts.stored > 0 {
        file_of_batch.name = store.file_name(name);
        file_of_batch.rows = counts.stored;
        file_of_batch.bytes = store.write_table(&state::event_path(&file_of_batch), &table)?;
    }
    store.commit(Record::Ingest {
        source: name.to_string(),
        batch: Batch {
            name: file.to_string(),
            late: counts.late,
            file: file_of_batch,
        },
        watermark: counts.watermark,
    })?;
    store.keys[place] = keys;
    Ok(counts)
}
