//! The samples of one dataset in one lane: its shards in order, and the shuffle buffer.

use std::sync::Arc;

use crate::fault::{fault, Fault, Result};
use crate::hash::{seed, Rng};
use crate::position::{Bad, SampleId, SourceState};
use crate::samples::{open_shard, Sample};
use crate::settings::Config;

/// A sample as it stands in buffers and rows.
pub struct Item {
    pub dataset: usize,
    pub id: SampleId,
    pub prompt: usize,
    /// With the end token.
    pub tokens: Vec<u16>,
}

pub struct Source {
    config: Arc<Config>,
    dataset: usize,
    lane: usize,
    /// The shards of this epoch that belong to the lane.
    shards: Vec<usize>,
    /// What is left of the last opened shard.
    rest: std::vec::IntoIter<Sample>,
    buffer: Vec<Arc<Item>>,
    /// The counts. Its buffer is empty: that of the source counts.
    state: SourceState,
}

/// The shards of a dataset in the order of an epoch, for one lane.
pub fn shard_order(config: &Config, dataset: usize, epoch: u64, lane: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..config.manifests[dataset].shards.len()).collect();
    if config.settings.shuffle_shards {
        let mut generator = Rng::new(seed(&[config.settings.seed, 1, dataset as u64, epoch]));
        for i in (1..order.len()).rev() {
            order.swap(i, generator.below(i + 1));
        }
    }
    order
        .into_iter()
        .skip(lane)
        .step_by(config.settings.lanes())
        .collect()
}

pub fn first_generator(config: &Config, dataset: usize, epoch: u64, lane: usize) -> u64 {
    seed(&[config.settings.seed, 2, dataset as u64, epoch, lane as u64])
}

pub fn shard_fault(config: &Config, dataset: usize, shard: usize, problem: &str) -> Fault {
    fault(
        "shard",
        format!(
            "{}: {problem}",
            config.manifests[dataset].shards[shard].file
        ),
    )
}

/// All samples of a shard, or its fault.
pub fn load_shard(
    config: &Config,
    dataset: usize,
    shard: usize,
) -> std::result::Result<Vec<Sample>, &'static str> {
    let manifest = &config.manifests[dataset];
    open_shard(
        &manifest.dir,
        &manifest.shards[shard],
        manifest.kind,
        &config.vocabulary,
    )
}

pub fn make_item(config: &Config, dataset: usize, id: SampleId, sample: &Sample) -> Arc<Item> {
    let mut tokens = sample.tokens(&config.vocabulary);
    tokens.ids.push(config.vocabulary.end());
    Arc::new(Item {
        dataset,
        id,
        prompt: tokens.prompt,
        tokens: tokens.ids,
    })
}

impl Source {
    /// A source that goes on from a state. Its buffer is still empty.
    pub fn new(
        config: Arc<Config>,
        dataset: usize,
        lane: usize,
        state: &SourceState,
    ) -> Result<Source> {
        let shards = shard_order(&config, dataset, state.epoch as u64, lane);
        let mut rest = Vec::new().into_iter();
        if state.sample >= 0 && !state.ended {
            let shard = shards[state.opened as usize - 1];
            let samples = load_shard(&config, dataset, shard)
                .map_err(|problem| shard_fault(&config, dataset, shard, problem))?;
            let at = state.sample as usize;
            if at >= samples.len() {
                return Err(fault("position", "state"));
            }
            rest = samples.into_iter();
            rest.by_ref().take(at).for_each(drop);
        }
        let state = SourceState {
            buffer: Vec::new(),
            ..state.clone()
        };
        Ok(Source {
            config,
            dataset,
            lane,
            shards,
            rest,
            buffer: Vec::new(),
            state,
        })
    }

    pub fn set_buffer(&mut self, buffer: Vec<Arc<Item>>) {
        self.buffer = buffer;
    }

    pub fn ended(&self) -> bool {
        self.state.ended
    }

    pub fn state(&self) -> SourceState {
        SourceState {
            buffer: self.buffer.iter().map(|item| item.id).collect(),
            ..self.state.clone()
        }
    }

    /// Draws a sample, or ends the dataset in this lane.
    pub fn draw(&mut self) -> Result<Option<Arc<Item>>> {
        let limit = self.config.settings.buffer;
        loop {
            while self.buffer.len() < limit {
                let Some(item) = self.read()? else { break };
                self.buffer.push(item);
            }
            if !self.buffer.is_empty() {
                let mut generator = Rng::new(self.state.generator);
                let item = self.buffer.swap_remove(generator.below(self.buffer.len()));
                self.state.generator = generator.state;
                self.state.given += 1;
                self.state.samples += 1;
                self.state.tokens += item.tokens.len() as i64;
                return Ok(Some(item));
            }
            let epochs = self.config.settings.datasets[self.dataset].epochs;
            if self.state.given == 0 || self.state.epoch + 1 == epochs {
                self.state.ended = true;
                return Ok(None);
            }
            self.start_epoch(self.state.epoch + 1);
        }
    }

    fn start_epoch(&mut self, epoch: i64) {
        self.state.epoch = epoch;
        self.state.given = 0;
        self.state.opened = 0;
        self.state.generator = first_generator(&self.config, self.dataset, epoch as u64, self.lane);
        self.shards = shard_order(&self.config, self.dataset, epoch as u64, self.lane);
    }

    /// The next sample of the epoch that is neither too short nor too long.
    fn read(&mut self) -> Result<Option<Arc<Item>>> {
        loop {
            while let Some(sample) = self.rest.next() {
                let place = self.state.sample;
                self.state.sample = if self.rest.len() == 0 { -1 } else { place + 1 };
                let limits = &self.config.settings.datasets[self.dataset];
                let shard = self.shards[self.state.opened as usize - 1];
                let item = make_item(
                    &self.config,
                    self.dataset,
                    SampleId {
                        shard,
                        sample: place as usize,
                    },
                    &sample,
                );
                let size = item.tokens.len() - 1;
                if size < limits.min_tokens {
                    self.state.short += 1;
                } else if limits.max_tokens > 0 && size > limits.max_tokens {
                    self.state.long += 1;
                } else {
                    return Ok(Some(item));
                }
            }
            let Some(&shard) = self.shards.get(self.state.opened as usize) else {
                return Ok(None);
            };
            self.state.opened += 1;
            self.state.shards += 1;
            match load_shard(&self.config, self.dataset, shard) {
                Ok(samples) => {
                    self.state.sample = if samples.is_empty() { -1 } else { 0 };
                    self.rest = samples.into_iter();
                }
                Err(problem) if self.config.settings.skip_damaged => {
                    if self.state.bad.iter().all(|bad| bad.shard != shard) {
                        self.state.bad.push(Bad {
                            shard,
                            fault: problem.to_string(),
                        });
                    }
                }
                Err(problem) => {
                    return Err(shard_fault(&self.config, self.dataset, shard, problem))
                }
            }
        }
    }
}
