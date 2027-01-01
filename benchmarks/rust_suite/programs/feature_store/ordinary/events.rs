//! The events that count for a view, sorted by entity and time.

use crate::column::Column;
use crate::error::Result;
use crate::evaluate;
use crate::keys::order_by_key;
use crate::registry::{Body, View};
use crate::state;
use crate::store::Store;

pub struct Events {
    /// The columns of the source, of which only those that the view uses are filled.
    pub columns: Vec<Column>,
    pub times: Vec<i64>,
    pub entity_column: usize,
    /// The events of entity `k`, in ascending order of the entities, are those from
    /// `starts[k]` up to `starts[k + 1]`.
    pub starts: Vec<usize>,
}

/// The places of the source's columns that a view needs.
fn used_columns(view: &View, time: usize) -> Vec<usize> {
    let mut used = view.filter_columns();
    used.extend([view.entity_column, time]);
    for output in &view.outputs {
        if let Body::Feature(feature) = &output.body {
            used.extend(feature.field);
        }
    }
    used.sort_unstable();
    used.dedup();
    used
}

/// Reads the events from the time `since` on for which the condition of the view is
/// true. Late events count only in the first `absorbed` batches.
pub fn read_events(store: &Store, view: &View, absorbed: usize, since: i64) -> Result<Events> {
    let source = &store.state.registry.sources[view.source];
    let used = used_columns(view, source.time());
    let empty: Vec<Column> = source
        .columns
        .iter()
        .map(|column| Column::new(column.kind))
        .collect();
    let mut columns = empty.clone();

    for (place, batch) in store.state.sources[view.source].batches.iter().enumerate() {
        if batch.file.rows == 0 {
            continue;
        }
        let file = store.open_table(&state::event_path(&batch.file))?;
        let groups = file.groups_from(source.time(), since);
        let mut read = empty.clone();
        for &column in &used {
            read[column] = file.read_groups(column, &groups)?;
        }
        let times = read[source.time()].numbers();
        let late = file.read_groups(source.late_column(), &groups)?;
        let mut counts: Vec<bool> = times
            .iter()
            .zip(late.numbers())
            .map(|(&time, &late)| time >= since && (late == 0 || place < absorbed))
            .collect();
        if let Some(filter) = &view.filter {
            let inputs: Vec<&Column> = read.iter().collect();
            let matching = evaluate::matches(filter, &inputs, times.len());
            for (count, matches) in counts.iter_mut().zip(matching) {
                *count &= matches;
            }
        }
        let rows: Vec<usize> = (0..times.len()).filter(|&row| counts[row]).collect();
        for &column in &used {
            columns[column].extend_from_rows(&read[column], &rows);
        }
    }

    let ordered = order_by_key(
        &columns[view.entity_column],
        columns[source.time()].numbers(),
    );
    for &column in &used {
        columns[column] = columns[column].take(&ordered.rows);
    }
    Ok(Events {
        times: columns[source.time()].numbers().to_vec(),
        starts: ordered.starts,
        entity_column: view.entity_column,
        columns,
    })
}
