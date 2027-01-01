//! The newest row of each entity of a view, for reading online.

use crate::colfile::Rows;
use crate::column::{Column, NO_ROW};
use crate::error::{Error, Result};
use crate::evaluate::choose_rows;
use crate::keys::Ranks;
use crate::offline::{view_name, Files};
use crate::state::{self, Record, StoredFile};
use crate::store::Store;

/// The column of the time in the files of a view.
const TIME: usize = 1;

pub struct Materialized {
    pub rows: usize,
    pub updated: usize,
    pub expired: usize,
}

/// Reads some columns of the online rows of a view, or gives `None` when it is not
/// online.
pub fn read(store: &Store, view: usize, places: &[usize]) -> Result<Option<Vec<Column>>> {
    let Some(online) = &store.state.views[view].online else {
        return Ok(None);
    };
    let schema = store.state.registry.views[view].schema();
    let file = store.open_table(&state::online_path(&online.file))?;
    let columns = places.iter().map(|&place| {
        let mut column = Column::new(schema[place].1);
        file.read_column(place, &mut column)?;
        Ok(column)
    });
    columns.collect::<Result<Vec<Column>>>().map(Some)
}

/// `online <view> <key>`: the columns with the one online row of an entity.
pub fn find(store: &Store, view: usize, key: i64) -> Result<Option<Vec<Column>>> {
    let places: Vec<usize> = (0..store.state.registry.views[view].outputs.len() + 2).collect();
    let Some(columns) = read(store, view, &places)? else {
        return Ok(None);
    };
    let row = columns[0].numbers.iter().position(|&other| other == key);
    Ok(row.map(|row| {
        let columns = columns.iter();
        columns.map(|column| column.take(&[row as u32])).collect()
    }))
}

/// The newest of some rows for each of their entities, in ascending order of these.
fn newest_rows(keys: &Column, times: &[i64], chosen: &[u32]) -> Vec<u32> {
    let chosen_keys: Vec<i64> = chosen
        .iter()
        .map(|&row| keys.numbers[row as usize])
        .collect();
    let ranks = Ranks::new(&chosen_keys, keys.kind);
    let mut newest = vec![NO_ROW; ranks.keys.len()];
    for (&row, &key) in chosen.iter().zip(&chosen_keys) {
        let best = &mut newest[ranks.rank(key) as usize];
        if *best == NO_ROW || times[*best as usize] <= times[row as usize] {
            *best = row;
        }
    }
    newest
}

/// `materialize <view>`
pub fn materialize(store: &mut Store, place: usize) -> Result<Materialized> {
    let view = store.state.registry.views[place].clone();
    let view_state = &store.state.views[place];
    let boundary = view_state.boundary;
    if boundary < 0 {
        return Err(Error::Empty);
    }
    let online = view_state.online.as_ref();
    let current = online.filter(|online| online.epoch == view_state.epoch);
    // Only rows after this time are read.
    let after = current.map_or(-1, |online| online.boundary);
    if let Some(online) = current.filter(|online| online.boundary == boundary) {
        return Ok(Materialized {
            rows: online.file.rows,
            updated: 0,
            expired: 0,
        });
    }

    let mut files = Files::new(&view);
    // The rows that are online come first.
    let mut old_rows = 0;
    if let Some(online) = current {
        let file = store.open_table(&state::online_path(&online.file))?;
        old_rows = file.rows();
        files.push(file);
    }
    let first = after.div_euclid(view.partition);
    for (_, parts) in view_state.parts.range(first..) {
        for file in parts {
            files.push(store.open_part(&view_name(&view), file)?);
        }
    }

    let (keys, times) = (files.read_column(0)?, files.read_column(TIME)?);
    let all_times = &times.numbers;
    let chosen = choose_rows(times.len(), |row| row < old_rows || all_times[row] > after);
    let newest = newest_rows(&keys, all_times, &chosen);
    let mut kept = newest.clone();
    kept.retain(|&row| boundary - all_times[row as usize] <= view.ttl);

    // The other columns are read only for these rows, in the order of the files.
    let mut by_place = kept.clone();
    by_place.sort_unstable();
    let order: Vec<u32> = kept
        .iter()
        .map(|row| by_place.partition_point(|other| other < row) as u32)
        .collect();
    let schema = view.schema();
    let mut columns = vec![keys.take(&by_place), times.take(&by_place)];
    for place in 2..schema.len() {
        columns.push(files.read_rows(place, &by_place)?);
    }

    let mut file = StoredFile {
        name: store.file_name(&view.label()),
        rows: kept.len(),
        bytes: 0,
    };
    let path = state::online_path(&file);
    let columns: Vec<&Column> = columns.iter().collect();
    file.bytes = store.write_table(&path, &schema, &columns, Rows::These(&order))?;
    store.commit(Record::Materialize {
        view: view_name(&view),
        boundary,
        file,
    })?;
    Ok(Materialized {
        rows: kept.len(),
        updated: chosen.len() - old_rows,
        expired: newest.len() - kept.len(),
    })
}

impl Materialized {
    pub fn line(&self) -> String {
        format!(
            "rows={} updated={} expired={}",
            self.rows, self.updated, self.expired
        )
    }
}
