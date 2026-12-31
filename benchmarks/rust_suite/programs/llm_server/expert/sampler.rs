//! Chooses a token from the scores of the model.
//!
//! Rounded scores are whole parts of 1024, so they are kept as integers. Ranking
//! is then a radix sort, and a score with a penalty is the only one that
//! needs a fraction.

use multiversion::multiversion;

use crate::random::Random;

const PARTS: f64 = 1024.0;

#[derive(Clone, Debug)]
pub struct Sampling {
    pub temperature: f64,
    pub top_k: usize,
    pub top_p: f64,
    pub penalty: f64,
}

/// The tokens of a request, each one once.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    tokens: Vec<u32>,
    bits: Vec<u64>,
}

impl Seen {
    pub fn add(&mut self, token: u32) {
        let (word, bit) = (token as usize / 64, 1 << (token % 64));
        if self.bits.len() <= word {
            self.bits.resize(word + 1, 0);
        }
        if self.bits[word] & bit == 0 {
            self.bits[word] |= bit;
            self.tokens.push(token);
        }
    }
}

/// Room for choosing, kept from token to token.
#[derive(Default)]
pub struct Sampler {
    /// The scores after rounding and the penalty.
    scores: Vec<f64>,
    /// The ranked tokens. While they are sorted, the distance from the first
    /// score stands above the token.
    order: Vec<u32>,
    spare: Vec<u32>,
    weights: Vec<f64>,
}

pub fn round_one(score: f64) -> f64 {
    (score * PARTS + 0.5).floor() / PARTS
}

#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn round_all(scores: &[f32], out: &mut [f64]) {
    for (out, &score) in out.iter_mut().zip(scores) {
        *out = (f64::from(score) * PARTS + 0.5).floor() / PARTS;
    }
}

#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn highest(scores: &[f64]) -> f64 {
    let (blocks, rest) = scores.as_chunks::<32>();
    let mut best = [f64::NEG_INFINITY; 32];
    for block in blocks {
        for (best, &score) in best.iter_mut().zip(block) {
            *best = if score > *best { score } else { *best };
        }
    }
    best.iter()
        .chain(rest)
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
}

/// If all scores are whole parts so close to the first one that the parts between fit
/// in 16 bits, and the tokens as well.
#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn are_close(scores: &[f64], first: f64) -> bool {
    let good = |score: f64| (first - score < 64.0) & ((score * PARTS).floor() == score * PARTS);
    scores.len() <= 1 << 16
        && first.abs() < 1e9
        && scores
            .iter()
            .fold(true, |close, &score| close & good(score))
}

/// Writes for each token its distance from the first score and then its number. The
/// distance is a whole number below 2^16.
#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn write_entries(scores: &[f64], first: f64, out: &mut [u32]) {
    for (token, (out, &score)) in out.iter_mut().zip(scores).enumerate() {
        // SAFETY: the number is not negative and far below 2^31.
        let distance = unsafe { ((first - score) * PARTS).to_int_unchecked::<i32>() };
        *out = (distance as u32) << 16 | token as u32;
    }
}

/// `e^x` for numbers that are not above 0, off by at most about one bit.
/// `e^0` is exactly 1.
#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl+fma", "x86_64+avx2+fma"))]
fn exp_all(numbers: &mut [f64]) {
    const SHIFT: f64 = 6_755_399_441_055_744.0;
    const LN2_HIGH: f64 = 6.931_471_803_691_238e-1;
    const LN2_LOW: f64 = 1.908_214_929_270_587_7e-10;
    // One divided by the factorials from 13 to 2.
    const TERMS: [f64; 12] = [
        1.605_904_383_682_161_5e-10,
        2.087_675_698_786_81e-9,
        2.505_210_838_544_172e-8,
        2.755_731_922_398_589e-7,
        2.755_731_922_398_589e-6,
        2.480_158_730_158_73e-5,
        1.984_126_984_126_984e-4,
        1.388_888_888_888_889e-3,
        8.333_333_333_333_333e-3,
        4.166_666_666_666_666_4e-2,
        1.666_666_666_666_666_6e-1,
        0.5,
    ];
    for number in numbers {
        // Below this the result is not a normal number, and far too small to count.
        let x = if *number > -708.0 { *number } else { -708.0 };
        let moved = x * std::f64::consts::LOG2_E + SHIFT;
        let n = moved - SHIFT;
        let r = (x - n * LN2_HIGH) - n * LN2_LOW;
        let mut p = TERMS[0];
        let mut i = 1;
        while i < TERMS.len() {
            p = p * r + TERMS[i];
            i += 1;
        }
        let p = 1.0 + (r + r * r * p);
        let power = f64::from_bits(moved.to_bits().wrapping_add(1023) << 52);
        *number = if *number > -708.0 { p * power } else { 0.0 };
    }
}

impl Sampler {
    /// Takes the scores of the model.
    pub fn round(&mut self, scores: &[f32]) {
        self.scores.resize(scores.len(), 0.0);
        round_all(scores, &mut self.scores);
    }

    /// Takes scores that are rounded already.
    pub fn set(&mut self, scores: &[f64]) {
        self.scores.clear();
        self.scores.extend_from_slice(scores);
    }

    /// The best `count` tokens with their scores.
    pub fn ranked(&mut self, count: usize) -> Vec<(u32, f64)> {
        let first = highest(&self.scores);
        self.order_by_score(first, count);
        self.order
            .iter()
            .map(|&token| (token, self.scores[token as usize]))
            .collect()
    }

    /// Puts the best `count` tokens into `order`.
    fn order_by_score(&mut self, first: f64, count: usize) {
        if are_close(&self.scores, first) {
            self.rank(first, count);
            self.order.iter_mut().for_each(|entry| *entry &= 0xffff);
        } else {
            self.rank_fractions(count);
        }
    }

    /// Chooses a token.
    pub fn choose(&mut self, seen: &Seen, sampling: &Sampling, random: &mut Random) -> u32 {
        if sampling.penalty != 1.0 {
            for &token in &seen.tokens {
                let score = &mut self.scores[token as usize];
                *score = if *score > 0.0 {
                    *score / sampling.penalty
                } else {
                    *score * sampling.penalty
                };
            }
        }
        let first = highest(&self.scores);
        if sampling.temperature == 0.0 {
            return self
                .scores
                .iter()
                .position(|&score| score == first)
                .unwrap_or(0) as u32;
        }
        let count = if sampling.top_k > 0 {
            sampling.top_k.min(self.scores.len())
        } else {
            self.scores.len()
        };
        self.order_by_score(first, count);
        self.weights.clear();
        let scores = self.order.iter().map(|&token| self.scores[token as usize]);
        self.weights
            .extend(scores.map(|score| (score - first) / sampling.temperature));
        exp_all(&mut self.weights);

        let mut total: f64 = self.weights.iter().sum();
        let mut kept = self.weights.len();
        if sampling.top_p < 1.0 {
            let limit = sampling.top_p * total;
            let mut sum = 0.0;
            for (place, weight) in self.weights.iter().enumerate() {
                sum += weight;
                if sum >= limit {
                    kept = place + 1;
                    total = sum;
                    break;
                }
            }
        }
        let limit = random.fraction() * total;
        let mut sum = 0.0;
        let place = self.weights[..kept].iter().position(|weight| {
            sum += weight;
            sum > limit
        });
        self.order[place.unwrap_or(kept - 1)]
    }

    /// Puts the best `count` tokens into `order`. The scores must be whole parts and
    /// close to the first one.
    fn rank(&mut self, first: f64, count: usize) {
        self.order.resize(self.scores.len(), 0);
        write_entries(&self.scores, first, &mut self.order);
        if count * 8 <= self.order.len() && self.keep_near(count) {
            self.order.sort_unstable();
            self.order.truncate(count);
            return;
        }
        // The tokens are in order already, and each pass keeps the order of equal ones.
        let mut starts = [[0u32; 256]; 2];
        for entry in &self.order {
            starts[0][(entry >> 16) as usize & 255] += 1;
            starts[1][(entry >> 24) as usize] += 1;
        }
        self.spare.resize(self.order.len(), 0);
        for (starts, shift) in starts.iter_mut().zip([16, 24]) {
            let mut start = 0;
            for place in starts.iter_mut() {
                start += std::mem::replace(place, start);
            }
            for &entry in &self.order {
                let place = &mut starts[(entry >> shift) as usize & 255];
                self.spare[*place as usize] = entry;
                *place += 1;
            }
            std::mem::swap(&mut self.order, &mut self.spare);
        }
        self.order.truncate(count);
    }

    /// Drops most tokens that are not among the best `count`. False if it can't
    /// tell, and then all are still there.
    fn keep_near(&mut self, count: usize) -> bool {
        // Tokens by their distance from the first score, in steps of 1/16.
        const SHIFT: u32 = 22;
        let mut counts = [0u32; 1024];
        for entry in &self.order {
            counts[(entry >> SHIFT) as usize] += 1;
        }
        let mut sum = 0;
        let last = counts.iter().position(|near| {
            sum += near;
            sum as usize >= count
        });
        let Some(last) = last else { return false };
        let limit = ((last as u64 + 1) << SHIFT) - 1;
        let mut kept = 0;
        for at in 0..self.order.len() {
            let entry = self.order[at];
            self.order[kept] = entry;
            kept += usize::from(u64::from(entry) <= limit);
        }
        self.order.truncate(kept);
        true
    }

    /// The same as `rank` for any scores.
    fn rank_fractions(&mut self, count: usize) {
        let scores = &self.scores;
        self.order.clear();
        self.order.extend(0..scores.len() as u32);
        self.order.sort_unstable_by(|&left, &right| {
            scores[right as usize]
                .total_cmp(&scores[left as usize])
                .then(left.cmp(&right))
        });
        self.order.truncate(count);
    }
}
