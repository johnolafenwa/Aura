//! Computes the rows of views, and keeps them in files by partition.

use crate::calendar;
use crate::colfile::{ColumnFile, Rows};
use crate::column::Column;
use crate::error::{Error, Result};
use crate::evaluate::choose_rows;
use crate::events::read_events;
use crate::keys::order_by_key;
use crate::registry::View;
use crate::rows::{find_rows, Reach};
use crate::state::{self, Part, Record, StoredFile, ViewName};
use crate::store::Store;
use crate::value::Type;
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

/// Some rows of each partition, in ascending order of the partitions.
type Partitions = Vec<(i64, Vec<u32>)>;

/// Writes some rows, given by their columns, to a file of a partition.
fn write_part(
    store: &Store,
    view: &View,
    partition: i64,
    columns: &[Column],
    rows: &[u32],
) -> Result<Part> {
    let mut file = StoredFile {
        name: store.file_name(&partition.to_string()),
        rows: rows.len(),
        bytes: 0,
    };
    let path = state::offline_path(&view_name(view), &file);
    let columns: Vec<&Column> = columns.iter().collect();
    file.bytes = store.write_table(&path, &view.schema(), &columns, Rows::These(rows))?;
    Ok((partition, file))
}

struct NewRows {
    /// The columns of the view's files.
    columns: Vec<Column>,
    partitions: Partitions,
    entities: usize,
}

/// Puts rows in their partitions.
fn split(times: &[i64], partition: i64) -> Partitions {
    let first = times.iter().min().map_or(0, |time| time / partition);
    let last = times.iter().max().map_or(0, |time| time / partition);
    if last - first > times.len() as i64 {
        let mut places: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
        for (row, time) in times.iter().enumerate() {
            places.entry(time / partition).or_default().push(row as u32);
        }
        return places.into_iter().collect();
    }
    let mut places: Partitions = (first..=last).map(|place| (place, Vec::new())).collect();
    // Rows that follow each other are mostly of the same partition.
    let (mut place, mut start) = (0, first * partition);
    for (row, &time) in times.iter().enumerate() {
        if !(start..start + partition).contains(&time) {
            place = (time / partition - first) as usize;
            start = time / partition * partition;
        }
        places[place].1.push(row as u32);
    }
    places.retain(|(_, rows)| !rows.is_empty());
    places
}

/// Computes rows and puts them in their partitions.
fn compute_rows(store: &Store, place: usize, absorbed: usize, reach: &Reach) -> Result<NewRows> {
    let view = &store.state.registry.views[place];
    let windows = view.windows();
    let widest = windows.last().copied().unwrap_or(0);
    // Events before this time are in no window of the new rows.
    let since = reach.first.unwrap_or(reach.after) - widest - view.every;
    let events = read_events(store, place, absorbed, since)?;
    let rows = find_rows(&events.order, view.every, windows, reach);
    let outputs = compute_columns(&events, &rows, view);
    let partitions = split(&rows.times, view.partition);
    let mut columns = vec![
        Column::from_numbers(view.entity_kind, rows.entities),
        Column::from_numbers(Type::Time, rows.times),
    ];
    columns.extend(outputs);
    Ok(NewRows {
        columns,
        partitions,
        entities: rows.entity_count,
    })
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
    let new = compute_rows(store, place, state.absorbed, &reach)?;
    let parts = new
        .partitions
        .iter()
        .map(|(partition, rows)| write_part(store, &view, *partition, &new.columns, rows))
        .collect::<Result<Vec<Part>>>()?;
    let files = parts.len();
    store.commit(Record::Compute {
        view: view_name(&view),
        boundary,
        parts,
    })?;
    Ok(Computed {
        rows: new.columns[TIME].len(),
        entities: new.entities,
        files,
        from,
        to: boundary,
    })
}

/// Files with the same columns, whose rows are counted through all of them.
pub struct Files {
    files: Vec<ColumnFile>,
    /// The types of the columns.
    kinds: Vec<Type>,
}

impl Files {
    pub fn new(view: &View) -> Self {
        Files {
            files: Vec::new(),
            kinds: view.schema().iter().map(|&(_, kind)| kind).collect(),
        }
    }

    pub fn push(&mut self, file: ColumnFile) {
        self.files.push(file);
    }

    /// The parts of a view that are in some files.
    pub fn open<'a>(
        store: &Store,
        view: &View,
        parts: impl Iterator<Item = &'a StoredFile>,
    ) -> Result<Self> {
        let mut files = Files::new(view);
        let name = view_name(view);
        for part in parts {
            files.push(store.open_part(&name, part)?);
        }
        Ok(files)
    }

    pub fn read_column(&self, place: usize) -> Result<Column> {
        let rows = self.files.iter().map(ColumnFile::rows).sum();
        let mut column = Column::new(self.kinds[place]);
        column.numbers.reserve(rows);
        for file in &self.files {
            file.read_column(place, &mut column)?;
        }
        Ok(column)
    }

    /// The values of some rows, which are in ascending order.
    pub fn read_rows(&self, place: usize, mut rows: &[u32]) -> Result<Column> {
        let mut column = Column::new(self.kinds[place]);
        column.numbers.reserve(rows.len());
        let mut start = 0;
        for file in &self.files {
            let end = start + file.rows();
            let count = rows.partition_point(|&row| (row as usize) < end);
            let (here, rest) = rows.split_at(count);
            file.read_rows(place, here, start, &mut column)?;
            (rows, start) = (rest, end);
        }
        Ok(column)
    }
}

/// Reads the whole rows of a partition.
fn read_partition(store: &Store, view: &View, files: &[StoredFile]) -> Result<Vec<Column>> {
    let files = Files::open(store, view, files.iter())?;
    let places = 0..files.kinds.len();
    places.map(|place| files.read_column(place)).collect()
}

/// Rows of a view by entity and time.
fn sorted_rows(columns: &[Column]) -> Vec<u32> {
    let all: Vec<u32> = (0..columns[TIME].len() as u32).collect();
    let keys = &columns[0];
    order_by_key(&keys.numbers, keys.kind, &columns[TIME].numbers, &all).rows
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
    let new = compute_rows(store, place, absorbed, &reach)?;

    // The first partition keeps its rows before the time.
    let first = from / view.partition;
    let mut replaced: usize = state
        .parts
        .range(first..)
        .flat_map(|(_, files)| files)
        .map(|file| file.rows)
        .sum();
    let mut partitions = new.partitions.as_slice();
    let mut parts = Vec::new();
    if let Some(files) = state.parts.get(&first) {
        let old = read_partition(store, &view, files)?;
        let times = &old[TIME].numbers;
        let kept = choose_rows(times.len(), |row| times[row] < from);
        replaced -= kept.len();
        if !kept.is_empty() {
            let mut columns: Vec<Column> = old.iter().map(|column| column.take(&kept)).collect();
            if let Some(((partition, rows), rest)) = partitions.split_first() {
                if *partition == first {
                    for (column, new) in columns.iter_mut().zip(&new.columns) {
                        column.append(&new.take(rows));
                    }
                    partitions = rest;
                }
            }
            let rows = sorted_rows(&columns);
            parts.push(write_part(store, &view, first, &columns, &rows)?);
        }
    }
    for (partition, rows) in partitions {
        parts.push(write_part(store, &view, *partition, &new.columns, rows)?);
    }
    let files = parts.len();
    store.commit(Record::Backfill {
        view: view_name(&view),
        first,
        parts,
    })?;
    Ok(Backfilled {
        rows: new.columns[TIME].len(),
        replaced,
        files,
        from,
        to,
    })
}

/// `compact <view>`
pub fn compact(store: &mut Store, place: usize) -> Result<Compacted> {
    let view = store.state.registry.views[place].clone();
    let (mut merged, mut count) = (0, 0);
    let mut parts = Vec::new();
    for (&partition, files) in &store.state.views[place].parts {
        if files.len() > 1 {
            merged += files.len();
            let columns = read_partition(store, &view, files)?;
            let rows = sorted_rows(&columns);
            count += rows.len();
            parts.push(write_part(store, &view, partition, &columns, &rows)?);
        }
    }
    let files = parts.len();
    if files > 0 {
        store.commit(Record::Compact {
            view: view_name(&view),
            parts,
        })?;
    }
    Ok(Compacted {
        merged,
        files,
        rows: count,
    })
}

/// `show <view> <key>`: the columns of the rows of an entity by time.
pub fn entity_rows(store: &Store, place: usize, key: i64) -> Result<Vec<Column>> {
    let view = &store.state.registry.views[place];
    let schema = view.schema();
    let new = || schema.iter().map(|&(_, kind)| Column::new(kind));
    let mut found: Vec<Column> = new().collect();
    // The files know the least and the largest key only of numbers.
    let (least, largest) = match view.entity_kind {
        Type::Str => (i64::MIN, i64::MAX),
        _ => (key, key),
    };
    for file in store.state.views[place].parts.values().flatten() {
        let part = store.open_part(&view_name(view), file)?;
        for group in part.groups_with(0, least, largest) {
            let mut keys = Column::new(view.entity_kind);
            part.read_groups(0, &[group], &mut keys)?;
            let rows = choose_rows(keys.len(), |row| keys.numbers[row] == key);
            if rows.is_empty() {
                continue;
            }
            for (place, (found, mut column)) in found.iter_mut().zip(new()).enumerate() {
                part.read_groups(place, &[group], &mut column)?;
                found.append(&column.take(&rows));
            }
        }
    }
    let rows = sorted_rows(&found);
    Ok(found.iter().map(|column| column.take(&rows)).collect())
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
