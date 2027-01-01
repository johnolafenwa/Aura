//! A lane: draws samples, packs them and makes batches.

use std::collections::HashMap;
use std::sync::Arc;

use crate::batch;
use crate::fault::{fault, Result};
use crate::mixer::Mixer;
use crate::packer::{Packer, Piece, Row};
use crate::position::{LaneState, PieceState, RowState, SampleId};
use crate::samples::Sample;
use crate::settings::Config;
use crate::source::{load_shard, make_item, shard_fault, Item, Source};

pub struct Lane {
    config: Arc<Config>,
    worker: usize,
    sources: Vec<Source>,
    mixer: Mixer,
    packer: Packer,
    finished: bool,
    padding: i64,
    rows: i64,
}

/// A batch, and the state of its lane after it.
pub struct Made {
    pub payload: Vec<u8>,
    pub state: LaneState,
}

impl Lane {
    /// A lane that goes on from a state.
    pub fn new(config: Arc<Config>, rank: usize, worker: usize, state: &LaneState) -> Result<Lane> {
        let lane = rank * config.settings.workers + worker;
        let mut found = Found {
            config: &config,
            shards: HashMap::new(),
            items: HashMap::new(),
        };
        let mut sources = Vec::new();
        for (dataset, source) in state.sources.iter().enumerate() {
            let mut next = Source::new(config.clone(), dataset, lane, source)?;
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
        })
    }

    /// The next batch, or nothing once the lane has ended.
    pub fn next(&mut self) -> Result<Option<Made>> {
        let settings = &self.config.settings;
        let (size, sequence, partial) = (settings.batch, settings.sequence, settings.partial);
        while self.packer.done.len() < size && !self.finished {
            match self.draw()? {
                Some(item) => self.packer.add(item),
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
        let payload = batch::payload(
            &rows,
            sequence,
            self.worker,
            self.config.vocabulary.padding(),
        );
        Ok(Some(Made {
            payload,
            state: self.state(),
        }))
    }

    /// A sample of a dataset that the mixer chooses, or nothing once all have ended.
    fn draw(&mut self) -> Result<Option<Arc<Item>>> {
        loop {
            let datasets = self.config.settings.datasets.iter().enumerate();
            let live = datasets
                .filter(|(i, _)| !self.sources[*i].ended())
                .map(|(i, dataset)| (i, dataset.weight));
            let live: Vec<_> = live.collect();
            if live.is_empty() {
                return Ok(None);
            }
            let chosen = self.mixer.choose(&live);
            if let Some(item) = self.sources[chosen].draw()? {
                return Ok(Some(item));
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
        dataset: piece.item.dataset,
        id: piece.item.id,
        start: piece.start,
        length: piece.length,
    });
    pieces.collect()
}

/// Finds the samples that a state names, and reads each shard once.
struct Found<'a> {
    config: &'a Config,
    shards: HashMap<(usize, usize), Vec<Sample>>,
    items: HashMap<(usize, usize, usize), Arc<Item>>,
}

impl Found<'_> {
    fn item(&mut self, dataset: usize, id: SampleId) -> Result<Arc<Item>> {
        let SampleId { shard, sample } = id;
        if let Some(item) = self.items.get(&(dataset, shard, sample)) {
            return Ok(item.clone());
        }
        if !self.shards.contains_key(&(dataset, shard)) {
            let samples = load_shard(self.config, dataset, shard);
            let samples =
                samples.map_err(|problem| shard_fault(self.config, dataset, shard, problem))?;
            self.shards.insert((dataset, shard), samples);
        }
        let found = self.shards[&(dataset, shard)]
            .get(sample)
            .ok_or_else(|| fault("position", "state"))?;
        let item = make_item(self.config, dataset, id, found);
        self.items.insert((dataset, shard, sample), item.clone());
        Ok(item)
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
            if start + length > item.tokens.len() {
                return Err(fault("position", "state"));
            }
            row.add(Piece {
                item,
                start,
                length,
            });
        }
        Ok(row)
    }
}
