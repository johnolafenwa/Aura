//! AdamW with clipped gradients.

use ndarray::{Array2, Zip};

use crate::config::Config;
use crate::model::Model;

/// The two moments of each parameter.
#[derive(Debug)]
pub struct Optimizer {
    pub first: Vec<Array2<f32>>,
    pub second: Vec<Array2<f32>>,
}

/// The root of the sum of the squares of all gradients.
pub fn norm(gradients: &[Array2<f32>]) -> f64 {
    let squares = gradients
        .iter()
        .flatten()
        .map(|&g| f64::from(g) * f64::from(g));
    squares.sum::<f64>().sqrt()
}

impl Optimizer {
    pub fn new(model: &Model) -> Optimizer {
        let zeros = || {
            model
                .values
                .iter()
                .map(|value| Array2::zeros(value.raw_dim()))
                .collect()
        };
        Optimizer {
            first: zeros(),
            second: zeros(),
        }
    }

    /// Does one update. The answer is false if a number is not finite after it.
    pub fn step(
        &mut self,
        model: &mut Model,
        gradients: &[Array2<f32>],
        config: &Config,
        step: usize,
    ) -> bool {
        let rate = config.rate_at(step);
        let (beta1, beta2) = (config.beta1 as f32, config.beta2 as f32);
        let (rest1, rest2) = ((1.0 - config.beta1) as f32, (1.0 - config.beta2) as f32);
        let grown1 = 1.0 - config.beta1.powi(step as i32);
        let grown2 = 1.0 - config.beta2.powi(step as i32);
        let mut is_finite = true;
        for (i, values) in model.values.iter_mut().enumerate() {
            let decay = config.is_decayed(&model.parameters[i].name);
            let kept = if decay {
                (1.0 - rate * config.decay) as f32
            } else {
                1.0
            };
            Zip::from(values)
                .and(&mut self.first[i])
                .and(&mut self.second[i])
                .and(&gradients[i])
                .for_each(|w, m, v, &g| {
                    *m = beta1 * *m + rest1 * g;
                    *v = beta2 * *v + rest2 * g * g;
                    let change = rate * (f64::from(*m) / grown1)
                        / ((f64::from(*v) / grown2).sqrt() + config.epsilon);
                    *w = *w * kept - change as f32;
                    is_finite &= w.is_finite() && v.is_finite();
                });
        }
        is_finite
    }
}
