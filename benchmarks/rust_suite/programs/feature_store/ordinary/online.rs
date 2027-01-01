//! The newest row of each entity of a view, for reading online.

use crate::column::{Column, Table};
use crate::error::{Error, Result};
use crate::keys::{order_by_key, KeyIndex, Ordered};
use crate::offline::view_name;
use crate::state::{self, Record, StoredFile};
use crate::store::Store;

pub struct OnlineRows {
    pub table: Table,
    /// The row of each entity.
    index: KeyIndex,
}

pub struct Materialized {
    pub rows: usize,
    pub updated: usize,
    pub expired: usize,
}

impl OnlineRows {
    /// Reads the online rows of a view, or gives `None` when it is not online.
    pub fn read(store: &Store, place: usize) -> Result<Option<Self>> {
        let Some(online) = &store.state.views[place].online else {
            return Ok(None);
        };
        let file = store.open_table(&state::online_path(&online.file))?;
        let table = file.read_table()?;
        let mut index = KeyIndex::new(table.columns[0].kind);
        index.add_column(&table.columns[0]);
        Ok(Some(OnlineRows { table, index }))
    }

    /// The row and the boundary for the entity in one row of a column.
    pub fn find(&self, entities: &Column, row: usize) -> Option<(usize, i64)> {
        let place = self.index.find(entities, row)?;
        Some((place, self.table.columns[1].numbers()[place]))
    }

    /// The column of an output of the view.
    pub fn output(&self, output: usize) -> &Column {
        &self.table.columns[2 + output]
    }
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
    let mut table = Table::new(&view.schema());
    if let Some(online) = current {
        let file = store.open_table(&state::online_path(&online.file))?;
        table = file.read_table()?;
    }

    let mut updated = 0;
    let first = after.div_euclid(view.partition);
    for (_, files) in store.state.views[place].parts.range(first..) {
        for file in files {
            let part = store.open_part(&view_name(&view), file)?.read_table()?;
            let times = part.columns[1].numbers();
            let newer: Vec<usize> = (0..part.rows()).filter(|&row| times[row] > after).collect();
            updated += newer.len();
            table.append(part.take(&newer));
        }
    }

    let times = table.columns[1].numbers();
    let Ordered { rows, starts } = order_by_key(&table.columns[0], times);
    let newest: Vec<usize> = starts[1..].iter().map(|&end| rows[end - 1]).collect();
    let kept: Vec<usize> = newest
        .iter()
        .copied()
        .filter(|&row| boundary - times[row] <= view.ttl)
        .collect();
    let table = table.take(&kept);

    let mut file = StoredFile {
        name: store.file_name(&view.label()),
        rows: kept.len(),
        bytes: 0,
    };
    file.bytes = store.write_table(&state::online_path(&file), &table)?;
    store.commit(Record::Materialize {
        view: view_name(&view),
        boundary,
        file,
    })?;
    Ok(Materialized {
        rows: kept.len(),
        updated,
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
