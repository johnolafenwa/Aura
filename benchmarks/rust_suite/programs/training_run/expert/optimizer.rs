//! AdamW with clipped gradients.

use crate::config::Config;
use crate::kernels::{adam, Rule};
use crate::model::Model;

/// The two moments of each number of a model.
#[derive(Debug)]
pub struct Optimizer {
    pub first: Vec<f32>,
    pub second: Vec<f32>,
}

impl Optimizer {
    pub fn new(model: &Model) -> Optimizer {
        let zeros = || vec![0.0; model.values.len()];
        Optimizer {
            first: zeros(),
            second: zeros(),
        }
    }

    /// Does one update with the gradients times `clip`. The answer is false if a number is not
    /// finite after it.
    pub fn step(
        &mut self,
        model: &mut Model,
        slopes: &[f32],
        clip: f64,
        config: &Config,
        step: usize,
    ) -> bool {
        let rate = config.rate_at(step);
        let grown1 = 1.0 - config.beta1.powi(step as i32);
        let grown2 = 1.0 - config.beta2.powi(step as i32);
        let mut is_finite = true;
        for parameter in &model.parameters {
            let decay = if config.is_decayed(&parameter.name) {
                config.decay
            } else {
                0.0
            };
            let rule = Rule {
                clip: clip as f32,
                beta1: config.beta1 as f32,
                beta2: config.beta2 as f32,
                rest1: (1.0 - config.beta1) as f32,
                rest2: (1.0 - config.beta2) as f32,
                kept: (1.0 - rate * decay) as f32,
                rate: (rate / grown1) as f32,
                spread: (1.0 / grown2.sqrt()) as f32,
                // A smaller one could become 0, and then 0 / 0 is no number.
                epsilon: (config.epsilon as f32).max(f32::MIN_POSITIVE),
            };
            let place = parameter.place.clone();
            is_finite &= adam(
                model.level,
                &rule,
                &mut model.values[place.clone()],
                &mut self.first[place.clone()],
                &mut self.second[place.clone()],
                &slopes[place],
            );
        }
        model.turned.renew(model.level, &model.sizes, &model.values);
        is_finite
    }
}
