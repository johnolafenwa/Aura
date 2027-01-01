//! The events that count for a view, sorted by entity and time. What was read of a source
//! is kept, so that each batch is read once.

use crate::column::Column;
use crate::error::{Error, Result};
use crate::evaluate;
use crate::keys::{order_by_key, Ordered};
use crate::registry::{Body, View};
use crate::state;
use crate::store::Store;

const BLOCK: usize = 4096;

/// A column of a source in memory.
struct Loaded {
    column: Column,
    /// The values are those of so many batches.
    batches: usize,
}

/// The events of a source in memory, as far as they were needed.
#[derive(Default)]
pub struct SourceEvents {
    /// The source's columns and then `late`.
    columns: Vec<Loaded>,
    /// The largest time in each `BLOCK` events.
    largest: Vec<i64>,
    /// For each view that has a condition, and for the first events, if it is true.
    matching: Vec<Vec<bool>>,
}

pub struct Events {
    /// The columns of the source that the features of the view use, the others empty.
    pub fields: Vec<Column>,
    /// The events by entity and time. Its rows say nothing about `fields`, which are in
    /// this order.
    pub order: Ordered,
}

impl SourceEvents {
    fn prepare(&mut self, store: &Store, source: usize) {
        if self.columns.is_empty() {
            let schema = store.state.registry.sources[source].schema();
            let columns = schema.iter().map(|&(_, kind)| Loaded {
                column: Column::new(kind),
                batches: 0,
            });
            self.columns = columns.collect();
        }
    }

    /// Reads what is missing of a column.
    fn load(&mut self, store: &Store, source: usize, place: usize) -> Result<()> {
        let batches = &store.state.sources[source].batches;
        let loaded = &mut self.columns[place];
        for batch in &batches[loaded.batches..] {
            if batch.file.rows > 0 {
                let file = store.open_table(&state::event_path(&batch.file))?;
                if file.rows() != batch.file.rows {
                    return Err(Error::Corrupt);
                }
                file.read_column(place, &mut loaded.column)?;
            }
            loaded.batches += 1;
        }
        Ok(())
    }

    /// Takes in a new batch, where all before it are here.
    pub fn add_batch(&mut self, columns: &[Column], batches: usize) {
        for (loaded, column) in self.columns.iter_mut().zip(columns) {
            if loaded.batches + 1 == batches {
                loaded.column.append(column);
                loaded.batches = batches;
            }
        }
    }

    fn update_largest(&mut self, time: usize) {
        let times = &self.columns[time].column.numbers;
        // The last block may have been a part of one.
        self.largest.pop();
        let new = times[self.largest.len() * BLOCK..].chunks(BLOCK);
        let largest = new.map(|block| block.iter().copied().max().unwrap_or(i64::MIN));
        self.largest.extend(largest);
    }

    /// Evaluates the condition of a view for the events that are new since the last time.
    fn update_matching(&mut self, view: &View, place: usize, events: usize) {
        if self.matching.len() <= place {
            self.matching.resize_with(place + 1, Vec::new);
        }
        let Some(filter) = &view.filter else { return };
        let used = view.filter_columns();
        let known = self.matching[place].len();
        let inputs: Vec<Column> = self
            .columns
            .iter()
            .enumerate()
            .map(|(place, loaded)| match used.contains(&place) {
                true => loaded.column.slice_from(known),
                false => Column::new(loaded.column.kind),
            })
            .collect();
        let inputs: Vec<&Column> = inputs.iter().collect();
        let new = evaluate::matches(filter, &inputs, events - known);
        self.matching[place].extend(new);
    }
}

/// The places of the source's columns that features of a view use.
fn feature_columns(view: &View) -> Vec<usize> {
    let mut used = Vec::new();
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
pub fn read_events(store: &Store, place: usize, absorbed: usize, since: i64) -> Result<Events> {
    let view = &store.state.registry.views[place];
    let source = &store.state.registry.sources[view.source];
    let batches = &store.state.sources[view.source].batches;
    let in_features = feature_columns(view);
    let mut all = store.events.borrow_mut();
    if all.len() <= view.source {
        all.resize_with(view.source + 1, SourceEvents::default);
    }
    let known = &mut all[view.source];
    known.prepare(store, view.source);
    let mut used = view.filter_columns();
    used.extend(&in_features);
    used.extend([view.entity_column, source.time(), source.late_column()]);
    for &column in &used {
        if let Err(error) = known.load(store, view.source, column) {
            *known = SourceEvents::default();
            return Err(error);
        }
    }
    let count: usize = batches.iter().map(|batch| batch.file.rows).sum();
    known.update_largest(source.time());
    known.update_matching(view, place, count);

    // The events before this one are in an absorbed batch.
    let early = batches[..absorbed.min(batches.len())].iter();
    let absorbed_events: usize = early.map(|batch| batch.file.rows).sum();
    let column = |place: usize| &known.columns[place].column;
    let times = &column(source.time()).numbers;
    let late = &column(source.late_column()).numbers;
    let matching = view.filter.is_some().then_some(&known.matching[place]);
    let mut chosen = vec![0; count];
    let mut size = 0;
    for (block, _) in known
        .largest
        .iter()
        .enumerate()
        .filter(|&(_, &time)| time >= since)
    {
        let range = block * BLOCK..count.min((block + 1) * BLOCK);
        for event in range {
            chosen[size] = event as u32;
            let counts = (times[event] >= since)
                & ((late[event] == 0) | (event < absorbed_events))
                & matching.is_none_or(|matching| matching[event]);
            size += usize::from(counts);
        }
    }
    chosen.truncate(size);

    let keys = column(view.entity_column);
    let order = order_by_key(&keys.numbers, keys.kind, times, &chosen);
    let kinds = source.columns.iter().map(|column| column.kind);
    let mut fields: Vec<Column> = kinds.map(Column::new).collect();
    for place in in_features {
        fields[place] = column(place).take(&order.rows);
    }
    Ok(Events { fields, order })
}
