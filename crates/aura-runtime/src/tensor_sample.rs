//! Picking the next token of a language model from its scores.
//!
//! The device picks, so a server can start the next step before it knows
//! the token. A pick depends on the scores of its own row and on a seed
//! and a place, so a request gives the same text whatever shares its
//! batch.
//!
//! The scores of a row are turned into distances from the best one, in
//! steps of 1/32768 of the natural logarithm of the odds. The limits of
//! top-k and top-p fall between two such steps, so tokens that are closer
//! than one step are kept or dropped together. Adding up the odds in
//! integers makes their sum the same in any order, and so on any device.

use super::*;

/// Steps of distance for each unit of the logarithm of the odds.
pub(crate) const STEPS: f32 = 32768.0;

/// The distance of every token that is 32 units or more from the best.
pub(crate) const FARTHEST: usize = (1 << 20) - 1;

/// The odds of the best token, in the integers they are added in.
pub(crate) const UNIT_ODDS: f32 = (1_u64 << 40) as f32;

/// The parameters of a row: `float32` temperature and top-p, and `int64`
/// top-k, seed and place.
pub(crate) const FLOATS: usize = 2;
pub(crate) const INTEGERS: usize = 3;

/// Checks the operands and gives the shape of the result: a token for
/// each row.
pub(crate) fn result_shape(shapes: &[&[usize]]) -> Result<Vec<usize>> {
    match shapes {
        [&[rows, width], &[floats, FLOATS], &[integers, INTEGERS]]
            if floats == rows && integers == rows && width >= 1 =>
        {
            Ok(vec![rows])
        }
        _ => Err(tensor_error(
            "tensor::sample",
            format!(
                "expects scores of two axes and parameters for each row, found shapes {shapes:?}"
            ),
        )),
    }
}

/// The distance of a score from the best one.
fn distance(best: f32, score: f32, temperature: f32) -> usize {
    let steps = (best - score) / temperature * STEPS;
    // A score that is not a number is as far as can be.
    if steps < FARTHEST as f32 {
        steps as usize
    } else {
        FARTHEST
    }
}

/// The seed of the random numbers for one pick.
fn pick_seed(seed: i64, place: i64) -> i64 {
    tensor_kernels::random_bits(seed as u64, place as u64) as i64
}

/// The token of one row.
fn pick(scores: &[f32], temperature: f32, top_p: f32, top_k: i64, seed: i64, place: i64) -> i64 {
    let mut first = 0;
    for (token, &score) in scores.iter().enumerate() {
        if score > scores[first] || scores[first].is_nan() && !score.is_nan() {
            first = token;
        }
    }
    let best = scores[first];
    if temperature.is_nan() || temperature <= 0.0 || !best.is_finite() {
        return first as i64;
    }
    let mut kept: Vec<(usize, u64)> = scores
        .iter()
        .map(|&score| {
            let odds = (-((best - score) / temperature)).exp() * UNIT_ODDS;
            (distance(best, score, temperature), odds as u64)
        })
        .collect();
    let mut cut = FARTHEST;
    if top_k > 0 || top_p < 1.0 {
        kept.sort_unstable();
        if top_k > 0 && (top_k as u64) < kept.len() as u64 {
            cut = kept[top_k as usize - 1].0;
            kept.retain(|&(distance, _)| distance <= cut);
        }
        if top_p < 1.0 {
            let total: u64 = kept.iter().map(|&(_, odds)| odds).sum();
            let wanted = (total as f64 * f64::from(top_p.max(0.0))) as u64;
            let mut sum = 0;
            for &(distance, odds) in &kept {
                sum += odds;
                cut = distance;
                if sum >= wanted {
                    break;
                }
            }
        }
    }
    let seed = pick_seed(seed, place);
    let (mut token, mut most) = (first as i64, f32::NEG_INFINITY);
    for (at, &score) in scores.iter().enumerate() {
        if distance(best, score, temperature) > cut {
            continue;
        }
        // The largest of the scores plus such noise is each token with
        // its share of the odds.
        let part = ((tensor_kernels::random_bits(seed as u64, at as u64) >> 11) as f64 + 0.5)
            * f64::powi(0.5, 53);
        let height = (score - best) / temperature - (-(-(part as f32)).ln_1p()).ln();
        if height > most {
            (token, most) = (at as i64, height);
        }
    }
    token
}

/// The token of each row, by definition.
pub(crate) fn sample(inputs: &[&ArrayValue]) -> Result<ArrayValue> {
    let shapes: Vec<&[usize]> = inputs.iter().map(|input| &*input.shape).collect();
    let shape = result_shape(&shapes)?;
    let (scores, floats, integers) = (
        inputs[0].elements()?,
        inputs[1].elements()?,
        inputs[2].elements()?,
    );
    let (
        ArrayStorage::Float32(scores),
        ArrayStorage::Float32(floats),
        ArrayStorage::Int64(integers),
    ) = (&*scores, &*floats, &*integers)
    else {
        return Err(tensor_error(
            "tensor::sample",
            "expects float32 or 16-bit float scores",
        ));
    };
    let width = inputs[0].shape[1];
    let tokens: Vec<i64> = scores
        .chunks_exact(width)
        .zip(floats.chunks_exact(FLOATS))
        .zip(integers.chunks_exact(INTEGERS))
        .map(|((scores, floats), integers)| {
            pick(
                scores,
                floats[0],
                floats[1],
                integers[0],
                integers[1],
                integers[2],
            )
        })
        .collect();
    ArrayValue::new(
        shape.into(),
        ArrayStorage::Int64(tokens.into_boxed_slice().into()),
    )
}
