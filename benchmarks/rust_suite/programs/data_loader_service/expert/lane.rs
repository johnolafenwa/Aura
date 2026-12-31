//! A lane: draws samples, packs them and makes batches.

use std::collections::hash_map::{Entry, HashMap};
use std::sync::Arc;

use crate::batch;
use crate::fault::{fault, Result};
use crate::mixer::Mixer;
use crate::packer::{Packer, Piece, Row};
use crate::position::{LaneState, PieceState, RowState, SampleId};
use crate::samples::{Item, Shard};
use crate::settings::Config;
use crate::shelf::shard_fault;
use crate::source::Source;

pub struct Lane {
    config: Arc<Config>,
    worker: usize,
    sources: Vec<Source>,
    mixer: Mixer,
    packer: Packer,
    finished: bool,
    padding: i64,
    rows: i64,
    /// The datasets that have not ended, with their weights.
    live: Vec<(usize, i64)>,
}

/// A batch, and the state of its lane after it.
pub struct Made {
    /// Without its number and checksum.
    pub frame: Vec<u8>,
    pub state: LaneState,
}

impl Lane {
    /// A lane that goes on from a state.
    pub fn new(config: Arc<Config>, rank: usize, worker: usize, state: &LaneState) -> Result<Lane> {
        let lane = rank * config.settings.workers + worker;
        let mut found = Found {
            config: &config,
            shards: HashMap::new(),
            file: Vec::new(),
        };
        let mut sources = Vec::new();
        for (dataset, source) in state.sources.iter().enumerate() {
            let mut next = Source::new(&config, dataset, lane, source)?;
            next.set_buffer(
                source
                    .buffer
                    .iter()
                    .map(|&id| found.item(dataset, id))
                    .collect::<Result<_>>()?,
            );
            sources.push(next);
        }
        let done = state
            .done
            .iter()
            .map(|row| found.row(row))
            .collect::<Result<_>>()?;
        let open = state
            .open
            .iter()
            .map(|row| found.row(row))
            .collect::<Result<_>>()?;
        Ok(Lane {
            mixer: Mixer::new(&config.settings, state.mixer, state.credits.clone()),
            packer: Packer::new(&config.settings, open, done, state.truncated),
            finished: state.finished,
            padding: state.padding,
            rows: state.rows,
            config,
            worker,
            sources,
            live: Vec::new(),
        })
    }

    /// The next batch, or nothing once the lane has ended.
    pub fn next(&mut self) -> Result<Option<Made>> {
        let settings = &self.config.settings;
        let (size, sequence, partial) = (settings.batch, settings.sequence, settings.partial);
        while self.packer.done.len() < size && !self.finished {
            match self.draw()? {
                Some((dataset, item)) => self.packer.add(dataset, item),
                None => {
                    self.packer.finish();
                    self.finished = true;
                }
            }
        }
        let count = self.packer.done.len().min(size);
        if count == 0 || (count < size && !partial) {
            return Ok(None);
        }
        let rows: Vec<Row> = self.packer.done.drain(..count).collect();
        self.rows += count as i64;
        self.padding += rows
            .iter()
            .map(|row| (sequence - row.used) as i64)
            .sum::<i64>();
        let frame = batch::frame(
            &rows,
            sequence,
            self.worker,
            self.config.vocabulary.padding(),
        );
        Ok(Some(Made {
            frame,
            state: self.state(),
        }))
    }

    /// A sample of a dataset that the mixer chooses, or nothing once all have ended.
    fn draw(&mut self) -> Result<Option<(usize, Item)>> {
        loop {
            self.live.clear();
            for (i, dataset) in self.config.settings.datasets.iter().enumerate() {
                if !self.sources[i].ended() {
                    self.live.push((i, dataset.weight));
                }
            }
            if self.live.is_empty() {
                return Ok(None);
            }
            let chosen = self.mixer.choose(&self.live);
            if let Some(item) = self.sources[chosen].draw(&self.config)? {
                return Ok(Some((chosen, item)));
            }
            self.mixer.end(chosen);
        }
    }

    fn state(&self) -> LaneState {
        LaneState {
            credits: self.mixer.credits.clone(),
            done: self.packer.done.iter().map(row_state).collect(),
            open: self.packer.open.iter().map(row_state).collect(),
            finished: self.finished,
            mixer: self.mixer.state(),
            padding: self.padding,
            rows: self.rows,
            truncated: self.packer.truncated,
            sources: self.sources.iter().map(Source::state).collect(),
        }
    }
}

fn row_state(row: &Row) -> RowState {
    let pieces = row.pieces.iter().map(|piece| PieceState {
        dataset: piece.dataset,
        id: SampleId {
            shard: piece.item.number,
            sample: piece.item.sample,
        },
        start: piece.start,
        length: piece.length,
    });
    pieces.collect()
}

/// Finds the samples that a state names, and reads each shard once.
struct Found<'a> {
    config: &'a Config,
    shards: HashMap<(usize, u32), Arc<Shard>>,
    /// Room to read files.
    file: Vec<u8>,
}

impl Found<'_> {
    fn item(&mut self, dataset: usize, id: SampleId) -> Result<Item> {
        let SampleId {
            shard: number,
            sample,
        } = id;
        let shard = match self.shards.entry((dataset, number)) {
            Entry::Occupied(found) => found.into_mut(),
            Entry::Vacant(place) => {
                let shard = self.config.open(dataset, number as usize, &mut self.file);
                let manifest = &self.config.manifests[dataset];
                place.insert(
                    shard.map_err(|problem| shard_fault(manifest, number as usize, problem))?,
                )
            }
        };
        if sample as usize >= shard.len() {
            return Err(fault("position", "state"));
        }
        Ok(shard.item(number, sample, &self.config.vocabulary))
    }

    fn row(&mut self, state: &RowState) -> Result<Row> {
        let mut row = Row::default();
        for &PieceState {
            dataset,
            id,
            start,
            length,
        } in state
        {
            let item = self.item(dataset, id)?;
            if start + length > item.entry.size as usize {
                return Err(fault("position", "state"));
            }
            row.add(Piece {
                dataset,
                item,
                start,
                length,
            });
        }
        Ok(row)
    }
}
