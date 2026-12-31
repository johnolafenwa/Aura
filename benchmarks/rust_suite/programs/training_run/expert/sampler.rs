//! Text that a model writes.

use crate::corpus::Vocabulary;
use crate::error::{Error, Result};
use crate::model::Model;
use crate::network::{highest, Growing, Workspace};
use crate::random::Rng;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// The most tokens to make.
    pub tokens: usize,
    pub temperature: f64,
    /// 0 for all tokens.
    pub top_k: usize,
    pub top_p: f64,
    pub seed: u64,
}

pub struct Sample {
    pub text: String,
    pub tokens: usize,
    /// The model wrote the end of the text.
    pub is_ended: bool,
}

pub fn sample(
    model: &Model,
    vocabulary: &Vocabulary,
    context: usize,
    prompt: &str,
    settings: &Settings,
) -> Result<Sample> {
    let mut rng = Rng::stream(settings.seed, 5, 0);
    let mut tokens = vec![vocabulary.end()];
    tokens.extend(vocabulary.encode(prompt)?);
    let start = tokens.len();
    let mut is_ended = false;
    let mut growing = Growing::new(&model.sizes);
    let mut work = None;
    while tokens.len() - start < settings.tokens {
        let scores = if tokens.len() <= context {
            for &token in &tokens[growing.len()..] {
                growing.add(model, token);
            }
            growing.scores()
        } else {
            // All places change when the window moves, so nothing can be kept.
            let work = work.get_or_insert_with(|| Workspace::new(&model.sizes, context));
            model.scores(&tokens[tokens.len() - context..], work);
            &work.scores[(context - 1) * model.sizes.vocabulary..]
        };
        if !scores.iter().all(|score| score.is_finite()) {
            return Err(Error::Diverged(None));
        }
        let token = choose(scores, settings, &mut rng) as u16;
        if token == vocabulary.end() {
            is_ended = true;
            break;
        }
        tokens.push(token);
    }
    let made = &tokens[start..];
    Ok(Sample {
        text: vocabulary.decode(made),
        tokens: made.len(),
        is_ended,
    })
}

fn choose(scores: &[f32], settings: &Settings, rng: &mut Rng) -> usize {
    if settings.temperature == 0.0 {
        return highest(scores);
    }
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| scores[b].partial_cmp(&scores[a]).expect("finite scores"));
    if settings.top_k > 0 {
        order.truncate(settings.top_k);
    }
    let share =
        |&token: &usize| (f64::from(scores[token] - scores[order[0]]) / settings.temperature).exp();
    let shares: Vec<f64> = order.iter().map(share).collect();
    let total: f64 = shares.iter().sum();
    let mut sum = 0.0;
    let mut sums = Vec::with_capacity(shares.len());
    for share in shares {
        sum += share / total;
        sums.push(sum);
        if sum >= settings.top_p {
            break;
        }
    }
    let goal = rng.unit() * sum;
    order[sums
        .iter()
        .position(|&sum| sum > goal)
        .unwrap_or(sums.len() - 1)]
}
