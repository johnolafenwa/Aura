//! Stores batches of events.

use crate::calendar;
use crate::colfile::Rows;
use crate::column::Column;
use crate::csv::{self, Field, Parsed, Reader};
use crate::error::{Error, Result};
use crate::keys::KeySet;
use crate::registry::Source;
use crate::state::{self, Batch, Record, StoredFile};
use crate::store::{file_path, Store};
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
fn read_keys(store: &Store, source: usize, key: usize) -> Result<KeySet> {
    let mut keys = KeySet::default();
    let kind = store.state.registry.sources[source].columns[key].kind;
    for batch in &store.state.sources[source].batches {
        if batch.file.rows > 0 {
            let file = store.open_table(&state::event_path(&batch.file))?;
            let mut column = Column::new(kind);
            file.read_column(key, &mut column)?;
            for &key in &column.numbers {
                keys.insert(key);
            }
        }
    }
    Ok(keys)
}

/// Reads the values of a record, and tells if all of them are good.
#[inline]
fn read_values(
    reader: &mut Reader,
    source: &Source,
    places: &[usize],
    fields: &[Field],
    values: &mut [Option<i64>],
) -> bool {
    for ((column, &place), value) in source.columns.iter().zip(places).zip(values) {
        *value = match reader.parse(fields[place], column.kind) {
            Parsed::Value(value) => Some(value),
            Parsed::Null if !column.required => None,
            _ => return false,
        };
    }
    true
}

/// Reads a batch into columns, and adds its keys to those of the source.
fn read_batch(
    source: &Source,
    text: &str,
    watermark: i64,
    load_keys: impl FnOnce() -> Result<Option<KeySet>>,
) -> Result<(Vec<Column>, Counts, Option<KeySet>)> {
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
    let schema = source.schema();
    let mut columns: Vec<Column> = schema.iter().map(|&(_, kind)| Column::new(kind)).collect();
    let mut values = vec![None; source.columns.len()];
    let mut fields = Vec::new();
    while let Some(good) = reader.read(&mut fields) {
        counts.records += 1;
        let good = good
            && fields.len() == header.len()
            && read_values(&mut reader, source, &places, &fields, &mut values);
        if !good {
            counts.rejected += 1;
            continue;
        }
        if let (Some(keys), Some(key)) = (&mut keys, source.key) {
            let key = values[key].expect("a key is required");
            if !keys.insert(key) {
                counts.duplicate += 1;
                continue;
            }
        }
        let time = values[source.time()].expect("a time is required");
        let late = watermark >= 0 && time < watermark - source.late;
        if late {
            counts.late += 1;
        } else {
            counts.watermark = counts.watermark.max(time);
        }
        counts.stored += 1;
        for (column, &value) in columns.iter_mut().zip(&values) {
            column.push(value);
        }
        columns[source.late_column()].push(Some(i64::from(late)));
    }
    Ok((columns, counts, keys))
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
    let text = csv::read_file(&file_path(directory, file))?;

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
    let (columns, counts, keys) = read_batch(&source, &text, watermark, load_keys)?;
    if events + counts.stored > MOST_EVENTS {
        return Err(Error::Full);
    }

    let mut file_of_batch = StoredFile::default();
    if counts.stored > 0 {
        file_of_batch.name = store.file_name(name);
        file_of_batch.rows = counts.stored;
        let path = state::event_path(&file_of_batch);
        let rows = Rows::All(counts.stored);
        let all: Vec<&Column> = columns.iter().collect();
        file_of_batch.bytes = store.write_table(&path, &source.schema(), &all, rows)?;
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
    if let Some(events) = store.events.get_mut().get_mut(place) {
        events.add_batch(&columns, store.state.sources[place].batches.len());
    }
    Ok(counts)
}
