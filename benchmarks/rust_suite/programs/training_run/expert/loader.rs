//! Batches of windows over the shards, in an order that is shuffled anew for each epoch.

use crate::config::Config;
use crate::dataset::{Dataset, Split};
use crate::error::{Error, Result};
use crate::random::Rng;

/// A shard among those of its split, and a window in it.
pub type Window = (usize, usize);

/// Windows of equal length, one after the other.
#[derive(Debug, Clone)]
pub struct Batch {
    pub windows: usize,
    pub inputs: Vec<u16>,
    pub targets: Vec<u16>,
}

#[derive(Debug)]
pub struct Loader {
    train: Vec<Vec<u16>>,
    validation: Vec<Vec<u16>>,
    validation_windows: Vec<Window>,
    context: usize,
    size: usize,
    seed: u64,
    most: usize,
    order: Vec<Window>,
    epoch: usize,
    position: usize,
}

fn count_windows(shard: &[u16], context: usize) -> usize {
    shard.len().saturating_sub(1) / context
}

impl Loader {
    pub fn new(dataset: &Dataset, config: &Config) -> Result<Loader> {
        let own = |split| {
            dataset
                .tokens(split)
                .into_iter()
                .map(<[u16]>::to_vec)
                .collect::<Vec<_>>()
        };
        let validation = own(Split::Validation);
        let windows = |(s, shard): (usize, &Vec<u16>)| {
            (0..count_windows(shard, config.context)).map(move |w| (s, w))
        };
        let mut loader = Loader {
            validation_windows: validation.iter().enumerate().flat_map(windows).collect(),
            train: own(Split::Train),
            validation,
            context: config.context,
            size: config.batch,
            seed: config.data_seed,
            most: config.evaluate_batches,
            order: Vec::new(),
            epoch: 0,
            position: 0,
        };
        loader.order = loader.epoch_order(0);
        if loader.order.is_empty() {
            return Err(Error::new("data", "train"));
        }
        if config.evaluate_every > 0 && loader.validation_windows.is_empty() {
            return Err(Error::new("data", "validation"));
        }
        Ok(loader)
    }

    fn epoch_order(&self, epoch: usize) -> Vec<Window> {
        let mut rng = Rng::stream(self.seed, 2, epoch as u64);
        let mut shards: Vec<usize> = (0..self.train.len()).collect();
        rng.shuffle(&mut shards);
        let mut order = Vec::new();
        for shard in shards {
            let start = order.len();
            order.extend((0..count_windows(&self.train[shard], self.context)).map(|w| (shard, w)));
            rng.shuffle(&mut order[start..]);
        }
        order
    }

    /// Goes to a place of an epoch, and tells whether the epoch has it.
    pub fn move_to(&mut self, epoch: usize, position: usize) -> bool {
        let order = self.epoch_order(epoch);
        if position > order.len() {
            return false;
        }
        (self.epoch, self.position, self.order) = (epoch, position, order);
        true
    }

    pub fn epoch(&self) -> usize {
        self.epoch
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn train_windows(&self) -> usize {
        self.order.len()
    }

    pub fn validation_windows(&self) -> usize {
        self.validation_windows.len()
    }

    /// The windows of the next batch.
    pub fn next_windows(&mut self) -> Vec<Window> {
        let mut found = Vec::with_capacity(self.size);
        while found.len() < self.size {
            if self.position == self.order.len() {
                self.epoch += 1;
                self.position = 0;
                self.order = self.epoch_order(self.epoch);
            }
            found.push(self.order[self.position]);
            self.position += 1;
        }
        found
    }

    pub fn next_batch(&mut self) -> Batch {
        let windows = self.next_windows();
        self.cut(&self.train, &windows)
    }

    fn cut(&self, shards: &[Vec<u16>], windows: &[Window]) -> Batch {
        let mut inputs = Vec::with_capacity(windows.len() * self.context);
        let mut targets = Vec::with_capacity(windows.len() * self.context);
        for &(shard, window) in windows {
            let start = window * self.context;
            inputs.extend(&shards[shard][start..start + self.context]);
            targets.extend(&shards[shard][start + 1..start + 1 + self.context]);
        }
        Batch {
            windows: windows.len(),
            inputs,
            targets,
        }
    }

    pub fn validation_batches(&self) -> impl Iterator<Item = Batch> + '_ {
        let most = if self.most == 0 {
            usize::MAX
        } else {
            self.most
        };
        self.validation_windows
            .chunks(self.size)
            .take(most)
            .map(|windows| self.cut(&self.validation, windows))
    }
}
