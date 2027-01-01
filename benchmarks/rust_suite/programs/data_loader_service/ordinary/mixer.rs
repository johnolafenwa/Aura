//! Which dataset the next sample of a lane comes from.

use crate::hash::{seed, Rng};
use crate::settings::Settings;

pub struct Mixer {
    /// The generator of `random`, or nothing for `even`.
    generator: Option<Rng>,
    pub credits: Vec<i64>,
}

impl Mixer {
    /// A mixer that goes on from the state of a generator and credits.
    pub fn new(settings: &Settings, state: u64, credits: Vec<i64>) -> Mixer {
        Mixer {
            generator: settings.random_mixing.then(|| Rng::new(state)),
            credits,
        }
    }

    pub fn first_state(settings: &Settings, lane: usize) -> u64 {
        if settings.random_mixing {
            seed(&[settings.seed, 3, lane as u64])
        } else {
            1
        }
    }

    pub fn state(&self) -> u64 {
        self.generator.map_or(1, |generator| generator.state)
    }

    /// Chooses among the live datasets, given with their weights. There is at least one.
    pub fn choose(&mut self, live: &[(usize, i64)]) -> usize {
        let total: i64 = live.iter().map(|(_, weight)| weight).sum();
        let Some(generator) = &mut self.generator else {
            for &(dataset, weight) in live {
                self.credits[dataset] += weight;
            }
            let mut chosen = live[0].0;
            for &(dataset, _) in live {
                if self.credits[dataset] > self.credits[chosen] {
                    chosen = dataset;
                }
            }
            self.credits[chosen] -= total;
            return chosen;
        };
        let mut left = (generator.next() % total as u64) as i64;
        for &(dataset, weight) in live {
            if left < weight {
                return dataset;
            }
            left -= weight;
        }
        unreachable!("the number is below the sum of the weights")
    }

    pub fn end(&mut self, dataset: usize) {
        self.credits[dataset] = 0;
    }
}
