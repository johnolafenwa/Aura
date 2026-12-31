//! The samples of one dataset in one lane: its shards in order, and the shuffle buffer.

use std::sync::Arc;

use crate::fault::{fault, Result};
use crate::hash::{seed, Rng};
use crate::position::{Bad, SampleId, SourceState};
use crate::samples::{Item, Shard};
use crate::settings::Config;
use crate::shelf::shard_fault;

pub struct Source {
    dataset: usize,
    lane: usize,
    /// The shards of this epoch that belong to the lane.
    shards: Vec<usize>,
    /// The last opened shard, while it has samples left.
    open: Option<Arc<Shard>>,
    buffer: Vec<Item>,
    /// Room to read files.
    file: Vec<u8>,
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

impl Source {
    /// A source that goes on from a state. Its buffer is still empty.
    pub fn new(
        config: &Config,
        dataset: usize,
        lane: usize,
        state: &SourceState,
    ) -> Result<Source> {
        let shards = shard_order(config, dataset, state.epoch as u64, lane);
        let (mut open, mut file) = (None, Vec::new());
        if state.sample >= 0 && !state.ended {
            let shard = shards[state.opened as usize - 1];
            let samples = config.open(dataset, shard, &mut file);
            let samples = samples
                .map_err(|problem| shard_fault(&config.manifests[dataset], shard, problem))?;
            if state.sample as usize >= samples.len() {
                return Err(fault("position", "state"));
            }
            open = Some(samples);
        }
        let state = SourceState {
            buffer: Vec::new(),
            ..state.clone()
        };
        Ok(Source {
            dataset,
            lane,
            shards,
            open,
            buffer: Vec::new(),
            file,
            state,
        })
    }

    pub fn set_buffer(&mut self, buffer: Vec<Item>) {
        self.buffer = buffer;
    }

    pub fn ended(&self) -> bool {
        self.state.ended
    }

    pub fn state(&self) -> SourceState {
        let buffer = self.buffer.iter().map(|item| SampleId {
            shard: item.number,
            sample: item.sample,
        });
        SourceState {
            buffer: buffer.collect(),
            ..self.state.clone()
        }
    }

    /// Draws a sample, or ends the dataset in this lane.
    pub fn draw(&mut self, config: &Config) -> Result<Option<Item>> {
        loop {
            if self.buffer.len() < config.settings.buffer {
                self.fill(config)?;
            }
            if !self.buffer.is_empty() {
                let mut generator = Rng::new(self.state.generator);
                let item = self.buffer.swap_remove(generator.below(self.buffer.len()));
                self.state.generator = generator.state;
                self.state.given += 1;
                self.state.samples += 1;
                self.state.tokens += i64::from(item.entry.size);
                return Ok(Some(item));
            }
            let epochs = config.settings.datasets[self.dataset].epochs;
            if self.state.given == 0 || self.state.epoch + 1 == epochs {
                self.state.ended = true;
                return Ok(None);
            }
            self.start_epoch(config, self.state.epoch + 1);
        }
    }

    fn start_epoch(&mut self, config: &Config, epoch: i64) {
        self.state.epoch = epoch;
        self.state.given = 0;
        self.state.opened = 0;
        self.state.generator = first_generator(config, self.dataset, epoch as u64, self.lane);
        self.shards = shard_order(config, self.dataset, epoch as u64, self.lane);
    }

    /// Reads until the buffer is full or the epoch has no more samples.
    fn fill(&mut self, config: &Config) -> Result<()> {
        let limits = &config.settings.datasets[self.dataset];
        let most = if limits.max_tokens == 0 {
            usize::MAX
        } else {
            limits.max_tokens
        };
        loop {
            if let Some(shard) = &self.open {
                let number = self.shards[self.state.opened as usize - 1] as u32;
                while self.buffer.len() < config.settings.buffer {
                    let sample = self.state.sample as usize;
                    if sample == shard.len() {
                        break;
                    }
                    self.state.sample += 1;
                    let item = shard.item(number, sample as u32, &config.vocabulary);
                    let size = item.entry.size as usize - 1;
                    if size < limits.min_tokens {
                        self.state.short += 1;
                    } else if size > most {
                        self.state.long += 1;
                    } else {
                        self.buffer.push(item);
                    }
                }
                if self.state.sample as usize == shard.len() {
                    self.state.sample = -1;
                    self.open = None;
                }
            }
            if self.buffer.len() >= config.settings.buffer {
                return Ok(());
            }
            let Some(&shard) = self.shards.get(self.state.opened as usize) else {
                return Ok(());
            };
            self.state.opened += 1;
            self.state.shards += 1;
            match config.open(self.dataset, shard, &mut self.file) {
                Ok(samples) if samples.len() == 0 => {}
                Ok(samples) => {
                    self.state.sample = 0;
                    self.open = Some(samples);
                }
                Err(problem) if config.settings.skip_damaged => {
                    if self.state.bad.iter().all(|bad| bad.shard != shard) {
                        self.state.bad.push(Bad {
                            shard,
                            fault: problem.to_string(),
                        });
                    }
                }
                Err(problem) => {
                    return Err(shard_fault(&config.manifests[self.dataset], shard, problem))
                }
            }
        }
    }
}
