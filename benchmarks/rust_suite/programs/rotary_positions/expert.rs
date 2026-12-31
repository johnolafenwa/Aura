//! Gives queries and keys their places in a text with rotary embeddings: each pair of
//! numbers is turned by an angle that grows with the position.
//!
//! The cosines are stored twice and the sines with their signs, one for each number, so
//! that a row is turned with plain lanes. The angles come from repeated turning.
use multiversion::multiversion;
use std::time::Instant;

const BASE: f64 = 10000.0;
const LANES: usize = 16;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
}

struct Turns {
    cosines: Vec<f32>,
    /// -sin and sin of each pair, for the two halves of the new pair.
    sines: Vec<f32>,
}

impl Turns {
    fn new(length: usize, size: usize, stretch: f64) -> Turns {
        let mut cosines = vec![0.0; length * size];
        let mut sines = vec![0.0; length * size];
        let speeds: Vec<(f64, f64)> = (0..size / 2)
            .map(|pair| (BASE.powf(-2.0 * pair as f64 / size as f64) / stretch).sin_cos())
            .collect();
        let mut angles = vec![(0.0f64, 1.0f64); size / 2];
        for (cosines, sines) in cosines
            .chunks_exact_mut(size)
            .zip(sines.chunks_exact_mut(size))
        {
            for (pair, (sine, cosine)) in angles.iter_mut().enumerate() {
                cosines[2 * pair..2 * pair + 2].fill(*cosine as f32);
                sines[2 * pair] = -*sine as f32;
                sines[2 * pair + 1] = *sine as f32;
                let (by_sine, by_cosine) = speeds[pair];
                (*sine, *cosine) = (
                    *sine * by_cosine + *cosine * by_sine,
                    *cosine * by_cosine - *sine * by_sine,
                );
            }
        }
        Turns { cosines, sines }
    }
}

/// Writes the turned rows into `turned` and returns their sum.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn rotate(x: &[f32], turned: &mut [f32], turns: &Turns, first: usize, length: usize) -> f64 {
    let size = turns.cosines.len() / (4 * length);
    let mut total = 0.0;
    for (row, (x, turned)) in x
        .chunks_exact(size)
        .zip(turned.chunks_exact_mut(size))
        .enumerate()
    {
        let at = (first + row % length) * size;
        let cosines = &turns.cosines[at..at + size];
        let sines = &turns.sines[at..at + size];
        for i in 0..size / 2 {
            turned[2 * i] = x[2 * i] * cosines[2 * i] + x[2 * i + 1] * sines[2 * i];
            turned[2 * i + 1] = x[2 * i + 1] * cosines[2 * i + 1] + x[2 * i] * sines[2 * i + 1];
        }
        let mut lanes = [0.0f32; LANES];
        let (chunks, rest) = turned.as_chunks::<LANES>();
        for chunk in chunks {
            for lane in 0..LANES {
                lanes[lane] += chunk[lane];
            }
        }
        total += (lanes.iter().sum::<f32>() + rest.iter().sum::<f32>()) as f64;
    }
    total
}

#[inline(always)]
fn dot(left: &[f32], right: &[f32]) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (lefts, last_left) = left.as_chunks::<LANES>();
    let (rights, last_right) = right.as_chunks::<LANES>();
    for (left, right) in lefts.iter().zip(rights) {
        for lane in 0..LANES {
            lanes[lane] += left[lane] * right[lane];
        }
    }
    let rest: f32 = last_left.iter().zip(last_right).map(|(a, b)| a * b).sum();
    lanes.iter().sum::<f32>() + rest
}

/// The mean score of each query with the key `distance` tokens before it.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn score_at(q: &[f32], k: &[f32], distance: usize, length: usize, size: usize) -> f64 {
    let block = length * size;
    let mut total = 0.0;
    for (q, k) in q.chunks_exact(block).zip(k.chunks_exact(block)) {
        for (later, earlier) in q[distance * size..]
            .chunks_exact(size)
            .zip(k.chunks_exact(size))
        {
            total += dot(later, earlier) as f64;
        }
    }
    total / (q.len() / block * (length - distance)) as f64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (texts, heads, length, size) = (args[0], args[1], args[2], args[3]);
    let steps = 4;
    let count = texts * heads * length * size;
    let mut rng = Rng { state: 6151 };
    let q = numbers(count, 3.0, &mut rng);
    let k = numbers(count, 3.0, &mut rng);
    let started = Instant::now();
    let turns = Turns::new(length * steps, size, 2.0);
    let mut turned_q = vec![0.0; count];
    let mut turned_k = vec![0.0; count];
    let (mut first_sum, mut near, mut far) = (0.0, 0.0, 0.0);
    for step in 0..steps {
        let sum = rotate(&q, &mut turned_q, &turns, step * length, length)
            + rotate(&k, &mut turned_k, &turns, step * length, length);
        first_sum += sum / count as f64;
        near += score_at(&turned_q, &turned_q, 1, length, size);
        far += score_at(&turned_q, &turned_k, 0, length, size)
            + score_at(&turned_k, &turned_k, length / 2, length, size);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "rotary_positions tokens={} heads={heads} size={size} mean={first_sum:.5} near={near:.4} far={far:.4}",
        texts * length * steps
    );
}
