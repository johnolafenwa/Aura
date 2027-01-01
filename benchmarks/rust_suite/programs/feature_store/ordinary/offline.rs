//! Computes the rows of views, and keeps them in files by partition.

use crate::calendar;
use crate::column::{Column, Table};
use crate::error::{Error, Result};
use crate::events::read_events;
use crate::keys::{order_by_key, KeyIndex};
use crate::registry::View;
use crate::rows::{find_rows, Reach};
use crate::state::{self, Part, Record, StoredFile, ViewName};
use crate::store::Store;
use crate::windows::compute_columns;
use std::collections::BTreeMap;

pub struct Computed {
    pub rows: usize,
    pub entities: usize,
    pub files: usize,
    pub from: i64,
    pub to: i64,
}

pub struct Backfilled {
    pub rows: usize,
    pub replaced: usize,
    pub files: usize,
    pub from: i64,
    pub to: i64,
}

pub struct Compacted {
    pub merged: usize,
    pub files: usize,
    pub rows: usize,
}

pub fn view_name(view: &View) -> ViewName {
    (view.name.clone(), view.version)
}

/// The column of the time in the files of a view.
const TIME: usize = 1;

/// Rows of a view by entity and time.
fn sorted(table: &Table) -> Table {
    let ordered = order_by_key(&table.columns[0], table.columns[TIME].numbers());
    table.take(&ordered.rows)
}

/// Writes one file for each partition of some rows.
fn write_partitions(
    store: &Store,
    view: &View,
    partitions: &BTreeMap<i64, Table>,
) -> Result<Vec<Part>> {
    let name = view_name(view);
    let mut parts = Vec::new();
    for (&partition, table) in partitions {
        let mut file = StoredFile {
            name: store.file_name(&partition.to_string()),
            rows: table.rows(),
            bytes: 0,
        };
        file.bytes = store.write_table(&state::offline_path(&name, &file), table)?;
        parts.push((partition, file));
    }
    Ok(parts)
}

/// Computes rows and puts them in their partitions. Gives the numbers of rows and
/// of entities too.
fn compute_rows(
    store: &Store,
    view: &View,
    absorbed: usize,
    reach: &Reach,
) -> Result<(BTreeMap<i64, Table>, usize, usize)> {
    let windows = view.windows();
    let widest = windows.last().copied().unwrap_or(0);
    // Events before this time are in no window of the new rows.
    let since = reach.first.unwrap_or(reach.after) - widest - view.every;
    let events = read_events(store, view, absorbed, since)?;
    let rows = find_rows(&events, view.every, windows, reach);
    let table = Table {
        names: view.schema().into_iter().map(|(name, _)| name).collect(),
        columns: compute_columns(&events, &rows, view),
    };
    let mut places: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (row, time) in rows.times.iter().enumerate() {
        places.entry(time / view.partition).or_default().push(row);
    }
    let partitions = places
        .into_iter()
        .map(|(partition, rows)| (partition, table.take(&rows)))
        .collect();
    Ok((partitions, table.rows(), rows.entity_count()))
}

/// `compute <view> to <time or closed>`, with `None` for closed.
pub fn compute(store: &mut Store, place: usize, to: Option<i64>) -> Result<Computed> {
    let view = store.state.registry.views[place].clone();
    let source = &store.state.sources[view.source];
    if source.watermark < 0 {
        return Err(Error::Open);
    }
    let closed = source.watermark - store.state.registry.sources[view.source].late;
    let boundary = to.unwrap_or(closed).div_euclid(view.every) * view.every;
    if boundary < 0 || boundary > closed {
        return Err(Error::Open);
    }
    let state = &store.state.views[place];
    let from = state.boundary;
    if boundary <= from {
        return Ok(Computed {
            rows: 0,
            entities: 0,
            files: 0,
            from,
            to: from,
        });
    }
    let reach = Reach {
        first: None,
        after: from,
        to: boundary,
    };
    let (partitions, rows, entities) = compute_rows(store, &view, state.absorbed, &reach)?;
    let parts = write_partitions(store, &view, &partitions)?;
    let files = parts.len();
    store.commit(Record::Compute {
        view: view_name(&view),
        boundary,
        parts,
    })?;
    Ok(Computed {
        rows,
        entities,
        files,
        from,
        to: boundary,
    })
}

/// Reads the parts of a partition one after another.
fn read_partition(store: &Store, view: &View, files: &[StoredFile]) -> Result<Table> {
    let mut table = Table::new(&view.schema());
    for file in files {
        table.append(store.open_part(&view_name(view), file)?.read_table()?);
    }
    Ok(table)
}

/// `backfill <view> from <time>`
pub fn backfill(store: &mut Store, place: usize, from: i64) -> Result<Backfilled> {
    let view = store.state.registry.views[place].clone();
    let state = &store.state.views[place];
    if state.boundary < 0 {
        return Err(Error::Empty);
    }
    let from = from.div_euclid(view.every) * view.every;
    let to = state.boundary;
    if from > to {
        return Err(Error::Open);
    }
    let absorbed = store.state.sources[view.source].batches.len();
    let reach = Reach {
        first: Some(from),
        after: from,
        to,
    };
    let (mut partitions, rows, _) = compute_rows(store, &view, absorbed, &reach)?;

    // The first partition keeps its rows before the time.
    let first = from / view.partition;
    let mut replaced: usize = state
        .parts
        .range(first..)
        .flat_map(|(_, files)| files)
        .map(|file| file.rows)
        .sum();
    if let Some(files) = state.parts.get(&first) {
        let old = read_partition(store, &view, files)?;
        let times = old.columns[TIME].numbers();
        let kept: Vec<usize> = (0..old.rows()).filter(|&row| times[row] < from).collect();
        replaced -= kept.len();
        if !kept.is_empty() {
            let mut table = old.take(&kept);
            if let Some(new) = partitions.remove(&first) {
                table.append(new);
            }
            partitions.insert(first, sorted(&table));
        }
    }
    let parts = write_partitions(store, &view, &partitions)?;
    let files = parts.len();
    store.commit(Record::Backfill {
        view: view_name(&view),
        first,
        parts,
    })?;
    Ok(Backfilled {
        rows,
        replaced,
        files,
        from,
        to,
    })
}

/// `compact <view>`
pub fn compact(store: &mut Store, place: usize) -> Result<Compacted> {
    let view = store.state.registry.views[place].clone();
    let mut merged = 0;
    let mut partitions = BTreeMap::new();
    for (&partition, files) in &store.state.views[place].parts {
        if files.len() > 1 {
            merged += files.len();
            partitions.insert(partition, sorted(&read_partition(store, &view, files)?));
        }
    }
    let rows = partitions.values().map(Table::rows).sum();
    if !partitions.is_empty() {
        let parts = write_partitions(store, &view, &partitions)?;
        store.commit(Record::Compact {
            view: view_name(&view),
            parts,
        })?;
    }
    Ok(Compacted {
        merged,
        files: partitions.len(),
        rows,
    })
}

/// `show <view> <key>`: the rows of an entity by time. The key is a column with one
/// row.
pub fn entity_rows(store: &Store, place: usize, key: &Column) -> Result<Table> {
    let view = &store.state.registry.views[place];
    let mut index = KeyIndex::new(key.kind);
    index.add_column(key);
    let mut found = Table::new(&view.schema());
    for file in store.state.views[place].parts.values().flatten() {
        let part = store.open_part(&view_name(view), file)?.read_table()?;
        let rows = 0..part.rows();
        let matching: Vec<usize> = rows
            .filter(|&row| index.find(&part.columns[0], row).is_some())
            .collect();
        found.append(part.take(&matching));
    }
    Ok(sorted(&found))
}

impl Computed {
    pub fn line(&self) -> String {
        format!(
            "rows={} entities={} files={} from={} to={}",
            self.rows,
            self.entities,
            self.files,
            calendar::time_or_dash(Some(self.from)),
            calendar::time_or_dash(Some(self.to))
        )
    }
}

impl Backfilled {
    pub fn line(&self) -> String {
        format!(
            "rows={} replaced={} files={} from={} to={}",
            self.rows,
            self.replaced,
            self.files,
            calendar::time_text(self.from),
            calendar::time_text(self.to)
        )
    }
}

impl Compacted {
    pub fn line(&self) -> String {
        format!(
            "merged={} files={} rows={}",
            self.merged, self.files, self.rows
        )
    }
}
