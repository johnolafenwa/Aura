//! Chooses a token from the scores of the model.

use std::cmp::Ordering;

use ndarray::ArrayView1;

use crate::random::Random;

#[derive(Clone, Debug)]
pub struct Sampling {
    pub temperature: f64,
    pub top_k: usize,
    pub top_p: f64,
    pub penalty: f64,
}

/// Rounds scores to whole parts of 1024, so that small errors don't matter.
pub fn round(scores: ArrayView1<f32>) -> Vec<f64> {
    scores
        .iter()
        .map(|&score| round_one(f64::from(score)))
        .collect()
}

pub fn round_one(score: f64) -> f64 {
    (score * 1024.0 + 0.5).floor() / 1024.0
}

/// The tokens with their scores from high to low, equal ones by number.
pub fn ranked(scores: &[f64]) -> Vec<(usize, f64)> {
    let mut order: Vec<(usize, f64)> = scores.iter().copied().enumerate().collect();
    order.sort_unstable_by(by_score);
    order
}

fn by_score(left: &(usize, f64), right: &(usize, f64)) -> Ordering {
    right.1.total_cmp(&left.1).then(left.0.cmp(&right.0))
}

/// Chooses from rounded scores. `seen` are the tokens so far, for the penalty.
pub fn choose(
    mut scores: Vec<f64>,
    seen: impl IntoIterator<Item = usize>,
    sampling: &Sampling,
    random: &mut Random,
) -> usize {
    if sampling.penalty != 1.0 {
        let mut done = vec![false; scores.len()];
        for token in seen {
            if !std::mem::replace(&mut done[token], true) {
                let score = &mut scores[token];
                *score = if *score > 0.0 {
                    *score / sampling.penalty
                } else {
                    *score * sampling.penalty
                };
            }
        }
    }
    if sampling.temperature == 0.0 {
        let mut best = 0;
        for (token, score) in scores.iter().enumerate() {
            if *score > scores[best] {
                best = token;
            }
        }
        return best;
    }
    let mut order = ranked(&scores);
    if sampling.top_k > 0 {
        order.truncate(sampling.top_k);
    }
    let first = order[0].1;
    let weights: Vec<f64> = order
        .iter()
        .map(|(_, score)| ((score - first) / sampling.temperature).exp())
        .collect();
    let mut total: f64 = weights.iter().sum();
    let mut kept = weights.len();
    if sampling.top_p < 1.0 {
        let limit = sampling.top_p * total;
        let mut sum = 0.0;
        for (place, weight) in weights.iter().enumerate() {
            sum += weight;
            if sum >= limit {
                kept = place + 1;
                break;
            }
        }
        total = weights[..kept].iter().sum();
    }
    let limit = random.fraction() * total;
    let mut sum = 0.0;
    let place = weights[..kept].iter().position(|weight| {
        sum += weight;
        sum > limit
    });
    order[place.unwrap_or(kept - 1)].0
}
