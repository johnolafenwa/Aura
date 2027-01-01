// Two layers of masked multi-head self-attention over flat lists of f32.
// Every sum adds in the same order as a plain loop. Many sums are made side by
// side instead, so the results are identical on every CPU.
const WIDTH: usize = 64;
const HEADS: usize = 4;
const HEAD_WIDTH: usize = 16;
const LANES: usize = 16;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Runs `$body` compiled for AVX2 where the CPU has it. The arithmetic is the
/// same either way, so the result is too.
macro_rules! widest {
    ($name:ident, $body:ident, ($($arg:ident: $kind:ty),*) $(-> $out:ty)?) => {
        fn $name($($arg: $kind),*) $(-> $out)? {
            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                #[target_feature(enable = "avx2")]
                unsafe fn wide($($arg: $kind),*) $(-> $out)? {
                    $body($($arg),*)
                }
                // SAFETY: the CPU has just been found to support AVX2.
                return unsafe { wide($($arg),*) };
            }
            $body($($arg),*)
        }
    };
}

/// Weights with one row for each input, so a row of outputs is summed at once.
struct Weights(Vec<[f32; WIDTH]>);

struct Layer {
    query: Weights,
    key: Weights,
    value: Weights,
    out: Weights,
}

fn random_list(rng: &mut Rng, count: usize, scale: f32) -> Vec<f32> {
    (0..count)
        .map(|_| (rng.next() % 2001 - 1000) as f32 / 1000.0 * scale)
        .collect()
}

fn make_weights(rng: &mut Rng) -> Weights {
    let list = random_list(rng, WIDTH * WIDTH, 0.2);
    Weights(
        (0..WIDTH)
            .map(|i| std::array::from_fn(|column| list[column * WIDTH + i]))
            .collect(),
    )
}

fn make_layer(rng: &mut Rng) -> Layer {
    Layer {
        query: make_weights(rng),
        key: make_weights(rng),
        value: make_weights(rng),
        out: make_weights(rng),
    }
}

#[inline(always)]
fn project_body(x: &[f32], weights: &Weights, out: &mut [f32]) {
    for (inputs, outputs) in x.chunks_exact(WIDTH).zip(out.chunks_exact_mut(WIDTH)) {
        for part in 0..WIDTH / LANES {
            let mut totals = [0.0f32; LANES];
            for (value, row) in inputs.iter().zip(&weights.0) {
                let row = &row[part * LANES..(part + 1) * LANES];
                for lane in 0..LANES {
                    totals[lane] += value * row[lane];
                }
            }
            outputs[part * LANES..(part + 1) * LANES].copy_from_slice(&totals);
        }
    }
}

widest!(project, project_body, (x: &[f32], weights: &Weights, out: &mut [f32]));

/// e to the power of each score less the largest, in place. The scores are never
/// above the largest. The f64 work is far more exact than the f32 result.
#[inline(always)]
fn exp_all(scores: &mut [f32], largest: f32) {
    const SHIFT: f64 = 6755399441055744.0;
    for score in scores {
        let x = ((*score - largest) as f64).max(-700.0);
        let shifted = x * std::f64::consts::LOG2_E + SHIFT;
        let whole = shifted - SHIFT;
        let r = x - whole * 6.93147180369123816490e-01 - whole * 1.90821492927058770002e-10;
        let mut p = 1.0 / 479001600.0;
        p = p * r + 1.0 / 39916800.0;
        p = p * r + 1.0 / 3628800.0;
        p = p * r + 1.0 / 362880.0;
        p = p * r + 1.0 / 40320.0;
        p = p * r + 1.0 / 5040.0;
        p = p * r + 1.0 / 720.0;
        p = p * r + 1.0 / 120.0;
        p = p * r + 1.0 / 24.0;
        p = p * r + 1.0 / 6.0;
        p = p * r + 0.5;
        p = p * r + 1.0;
        p = p * r + 1.0;
        // The low bits of `shifted` are the whole power of two.
        let power = f64::from_bits(shifted.to_bits().wrapping_add(1023) << 52);
        *score = (p * power) as f32;
    }
}

struct Work {
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    mixed: Vec<f32>,
    out: Vec<f32>,
    /// One head's keys: sixteen rows side by side for each input.
    keys: Vec<[[f32; LANES]; HEAD_WIDTH]>,
    scores: Vec<f32>,
}

#[inline(always)]
fn mix_body(work: &mut Work, padding: &[bool]) {
    let rows = padding.len();
    let scale = 1.0 / (HEAD_WIDTH as f32).sqrt();
    let Work {
        q,
        k,
        v,
        mixed,
        keys,
        scores,
        ..
    } = work;
    for head in 0..HEADS {
        let offset = head * HEAD_WIDTH;
        for row in 0..rows {
            let key = &k[row * WIDTH + offset..][..HEAD_WIDTH];
            for (lanes, value) in keys[row / LANES].iter_mut().zip(key) {
                lanes[row % LANES] = *value;
            }
        }
        for row in 0..rows {
            let query = &q[row * WIDTH + offset..][..HEAD_WIDTH];
            for (block, out) in keys[..row / LANES + 1]
                .iter()
                .zip(scores.chunks_exact_mut(LANES))
            {
                let mut totals = [0.0f32; LANES];
                for (x, lanes) in query.iter().zip(block) {
                    for lane in 0..LANES {
                        totals[lane] += x * lanes[lane];
                    }
                }
                for lane in 0..LANES {
                    out[lane] = totals[lane] * scale;
                }
            }
            // Later rows score minus a thousand million, which is a weight of zero.
            let scores = &mut scores[..row + 1];
            let mut largest = scores[row];
            for (score, &padded) in scores[..row].iter_mut().zip(padding) {
                if padded {
                    *score = -1000000000.0;
                }
                largest = if *score > largest { *score } else { largest };
            }
            exp_all(scores, largest);
            let mut total = 0.0;
            for score in scores.iter() {
                total += *score;
            }
            let mut sums = [0.0f32; HEAD_WIDTH];
            for (score, values) in scores.iter().zip(v.chunks_exact(WIDTH)) {
                let weight = score / total;
                let values = &values[offset..offset + HEAD_WIDTH];
                for i in 0..HEAD_WIDTH {
                    sums[i] += weight * values[i];
                }
            }
            mixed[row * WIDTH + offset..][..HEAD_WIDTH].copy_from_slice(&sums);
        }
    }
}

widest!(mix, mix_body, (work: &mut Work, padding: &[bool]));

fn main() {
    let rows: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 31 };
    let mut x = random_list(&mut rng, rows * WIDTH, 1.0);
    let padding: Vec<bool> = (0..rows).map(|_| rng.next() % 10 == 0).collect();
    let layers = [make_layer(&mut rng), make_layer(&mut rng)];
    let list = || vec![0.0f32; rows * WIDTH];
    let blocks = rows.div_ceil(LANES);
    let mut work = Work {
        q: list(),
        k: list(),
        v: list(),
        mixed: list(),
        out: list(),
        keys: vec![[[0.0; LANES]; HEAD_WIDTH]; blocks],
        scores: vec![0.0; blocks * LANES],
    };
    for layer in &layers {
        project(&x, &layer.query, &mut work.q);
        project(&x, &layer.key, &mut work.k);
        project(&x, &layer.value, &mut work.v);
        mix(&mut work, &padding);
        project(&work.mixed, &layer.out, &mut work.out);
        for (value, change) in x.iter_mut().zip(&work.out) {
            *value += change;
        }
    }
    let mut total = 0.0;
    let mut largest = x[0];
    for &value in &x {
        total += value as f64;
        largest = largest.max(value);
    }
    println!("masked_softmax_attention rows={rows} sum={total:.3} largest={largest:.3}");
}
