//! Speeds up a large language model with a small one: the small model guesses a few
//! tokens, and the large model checks them.
//!
//! The first layer is worked out once for every token in every place, positions are
//! checked one at a time so that nothing after a wrong guess is computed, and hidden
//! numbers that are zero are skipped. The loops use AVX2 when the processor has it.

const VOCAB: usize = 512;
const CONTEXT: usize = 4;
const WIDTH: usize = 32;
const HIDDEN: usize = 256;

type Row = [f64; VOCAB];

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }

    fn matrix(&mut self, count: usize, scale: f64) -> Vec<f64> {
        (0..count)
            .map(|_| (self.unit() * 2.0 - 1.0) * scale)
            .collect()
    }
}

/// e to the power x for x at most zero, from a polynomial, so that loops over it use
/// the lanes.
#[inline(always)]
fn exp(x: f64) -> f64 {
    let x = if x < -700.0 { -700.0 } else { x };
    // Adding this number rounds to a whole number in the low bits.
    let magic = 6755399441055744.0;
    let shifted = x * std::f64::consts::LOG2_E + magic;
    let whole = shifted - magic;
    let part = x - whole * 6.931_471_803_691_238e-1 - whole * 1.908_214_929_270_587_7e-10;
    let power = f64::from_bits(shifted.to_bits().wrapping_add(1023) << 52);
    let mut series = 1.0 / 479001600.0;
    series = series * part + 1.0 / 39916800.0;
    series = series * part + 1.0 / 3628800.0;
    series = series * part + 1.0 / 362880.0;
    series = series * part + 1.0 / 40320.0;
    series = series * part + 1.0 / 5040.0;
    series = series * part + 1.0 / 720.0;
    series = series * part + 1.0 / 120.0;
    series = series * part + 1.0 / 24.0;
    series = series * part + 1.0 / 6.0;
    series = series * part + 0.5;
    series = series * part + 1.0;
    (series * part + 1.0) * power
}

#[inline(always)]
fn sum(values: &Row) -> f64 {
    let mut sums = [0.0; 16];
    for chunk in values.as_chunks::<16>().0 {
        for (sum, value) in sums.iter_mut().zip(chunk) {
            *sum += value;
        }
    }
    sums.iter().sum()
}

#[inline(always)]
fn softmax(scores: &mut Row) {
    let mut tops = [f64::MIN; 16];
    for chunk in scores.as_chunks::<16>().0 {
        for (top, score) in tops.iter_mut().zip(chunk) {
            *top = if *score > *top { *score } else { *top };
        }
    }
    let top = tops.iter().copied().fold(f64::MIN, f64::max);
    for score in scores.iter_mut() {
        *score = exp(*score - top);
    }
    let scale = 1.0 / sum(scores);
    for score in scores {
        *score *= scale;
    }
}

#[inline(always)]
fn draw(weights: &Row, part: f64) -> usize {
    let mut left = sum(weights) * part;
    for (i, weight) in weights.iter().enumerate() {
        left -= weight;
        if left < 0.0 {
            return i;
        }
    }
    VOCAB - 1
}

#[derive(Default)]
struct Counts {
    rounds: usize,
    guessed: usize,
    accepted: usize,
    likelihood: f64,
}

struct Decoder {
    /// What each token adds to the hidden numbers at each distance.
    parts: Vec<[f64; HIDDEN]>,
    output: Vec<Row>,
    pairs: Vec<Row>,
    small: Vec<Row>,
    /// Running sums of the small model's rows, to look up a draw.
    sums: Vec<Row>,
    depth: usize,
    counts: Counts,
}

impl Decoder {
    #[inline(always)]
    fn new(depth: usize, rng: &mut Rng) -> Decoder {
        let rows = |values: Vec<f64>| values.as_chunks::<VOCAB>().0.to_vec();
        let mut pairs = rows(rng.matrix(VOCAB * VOCAB, 1.0));
        for value in pairs.as_flattened_mut() {
            *value = *value * *value * *value * 8.0;
        }
        let mut small = pairs.clone();
        small.iter_mut().for_each(softmax);
        let mut sums = small.clone();
        for row in &mut sums {
            let mut total = 0.0;
            for value in row {
                total += *value;
                *value = total;
            }
        }
        let embedding = rng.matrix(VOCAB * WIDTH, 1.0);
        let hidden = rng.matrix(CONTEXT * WIDTH * HIDDEN, 0.1);
        let output = rows(rng.matrix(HIDDEN * VOCAB, 0.2));
        let mut parts = vec![[0.0; HIDDEN]; CONTEXT * VOCAB];
        for (back, parts) in parts.as_chunks_mut::<VOCAB>().0.iter_mut().enumerate() {
            let hidden = &hidden.as_chunks::<HIDDEN>().0[back * WIDTH..];
            for (part, embedding) in parts.iter_mut().zip(embedding.as_chunks::<WIDTH>().0) {
                for (factor, row) in embedding.iter().zip(hidden) {
                    for (part, value) in part.iter_mut().zip(row) {
                        *part += factor * value;
                    }
                }
            }
        }
        Decoder {
            parts,
            output,
            pairs,
            small,
            sums,
            depth,
            counts: Counts::default(),
        }
    }

    /// The large model's chances after the last of these tokens.
    #[inline(always)]
    fn chances(&self, tokens: &[usize; CONTEXT]) -> Row {
        let [d, c, b, a] = *tokens;
        let a = &self.parts[a];
        let b = &self.parts[VOCAB + b];
        let c = &self.parts[2 * VOCAB + c];
        let d = &self.parts[3 * VOCAB + d];
        let mut used = [(0, 0.0); HIDDEN];
        let mut count = 0;
        for i in 0..HIDDEN {
            let value = a[i] + b[i] + c[i] + d[i];
            used[count] = (i, value);
            count += (value > 0.0) as usize;
        }
        let mut scores = self.pairs[tokens[CONTEXT - 1]];
        let (groups, rest) = used[..count].as_chunks::<4>();
        for [a, b, c, d] in groups {
            let (row_a, row_b) = (&self.output[a.0], &self.output[b.0]);
            let (row_c, row_d) = (&self.output[c.0], &self.output[d.0]);
            for i in 0..VOCAB {
                scores[i] += a.1 * row_a[i] + b.1 * row_b[i] + c.1 * row_c[i] + d.1 * row_d[i];
            }
        }
        for (row, factor) in rest {
            for (score, value) in scores.iter_mut().zip(&self.output[*row]) {
                *score += factor * value;
            }
        }
        softmax(&mut scores);
        scores
    }

    #[inline(always)]
    fn step(&mut self, tokens: &mut Vec<usize>, rng: &mut Rng) {
        let start = tokens.len();
        for _ in 0..self.depth {
            let sums = &self.sums[tokens[tokens.len() - 1]];
            let wanted = sums[VOCAB - 1] * rng.unit();
            tokens.push(sums.partition_point(|sum| *sum <= wanted).min(VOCAB - 1));
        }
        self.counts.rounds += 1;
        self.counts.guessed += self.depth;
        for at in start..=start + self.depth {
            let mut wanted = self.chances(tokens[at - CONTEXT..at].try_into().unwrap());
            if at == start + self.depth {
                let token = draw(&wanted, rng.unit());
                tokens.push(token);
                self.counts.likelihood += wanted[token].ln();
                return;
            }
            let guess = tokens[at];
            let offered = &self.small[tokens[at - 1]];
            if rng.unit() * offered[guess] < wanted[guess] {
                self.counts.accepted += 1;
                self.counts.likelihood += wanted[guess].ln();
                continue;
            }
            for (wanted, offered) in wanted.iter_mut().zip(offered) {
                let missing = *wanted - offered;
                *wanted = if missing > 0.0 { missing } else { 0.0 };
            }
            let token = draw(&wanted, rng.unit());
            self.counts.likelihood += (wanted[token] + offered[token]).ln();
            tokens.truncate(at);
            tokens.push(token);
            return;
        }
    }
}

#[inline(always)]
fn run(requests: usize, length: usize, depth: usize) {
    let mut rng = Rng { state: 6401 };
    let mut decoder = Decoder::new(depth, &mut rng);
    let mut total = 0;
    let mut checksum = 0;
    let mut tokens = Vec::with_capacity(CONTEXT + length + depth);
    for _ in 0..requests {
        tokens.clear();
        tokens.extend((0..CONTEXT).map(|_| rng.next() % VOCAB));
        while tokens.len() < CONTEXT + length {
            decoder.step(&mut tokens, &mut rng);
        }
        total += tokens.len() - CONTEXT;
        for token in &tokens {
            checksum = (checksum * 31 + token) % 1000000007;
        }
    }
    let Counts {
        rounds,
        guessed,
        accepted,
        likelihood,
    } = decoder.counts;
    println!(
        "speculative_decode requests={requests} tokens={total} rounds={rounds} guessed={guessed} accepted={accepted} likelihood={likelihood:.5} checksum={checksum}"
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn run_avx2(requests: usize, length: usize, depth: usize) {
    run(requests, length, depth);
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [requests, length, depth] = args[..] else {
        panic!("give the requests, the tokens for each and the guesses in a round")
    };
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        // SAFETY: the processor has both features.
        return unsafe { run_avx2(requests, length, depth) };
    }
    run(requests, length, depth);
}
