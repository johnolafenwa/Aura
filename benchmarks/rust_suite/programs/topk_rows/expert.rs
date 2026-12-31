//! Picks the best items for every person from a table of scores: the k largest of each
//! row in order, their places, and how the chosen items spread.
//!
//! Scores above the least kept one are gathered in blocks, and a full buffer is cut back
//! to the best k with a partial sort. A score and its place are one whole number.
use multiversion::multiversion;
use std::time::Instant;

const STEPS: i64 = 32768;
const BLOCK: usize = 64;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_scores(rows: usize, columns: usize, rng: &mut Rng) -> Vec<f32> {
    let mut values = Vec::with_capacity(rows * columns);
    for _ in 0..rows {
        let factor = 2 * (rng.next() % (STEPS / 2)) + 1;
        for column in 0..columns as i64 {
            values.push((rng.next() % 512 * STEPS + column * factor % STEPS) as f32);
        }
    }
    values
}

/// Larger for a larger score at or above zero.
fn pack(score: f32, place: usize) -> u64 {
    (score.to_bits() as u64) << 32 | place as u64
}

/// Leaves the k best in front and returns the least of them.
fn cut(kept: &mut Vec<u64>, k: usize) -> f32 {
    kept.select_nth_unstable_by(k - 1, |a, b| b.cmp(a));
    kept.truncate(k);
    f32::from_bits((kept[k - 1] >> 32) as u32)
}

/// Fills `kept` with the k best of the row, best first.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn top_row(row: &[f32], k: usize, kept: &mut Vec<u64>) {
    kept.clear();
    // The first scores set a limit that few others pass.
    let first = (4 * k).max(BLOCK).min(row.len());
    kept.extend(
        row[..first]
            .iter()
            .enumerate()
            .map(|(at, &score)| pack(score, at)),
    );
    let mut least = cut(kept, k);
    for (block, scores) in row[first..].chunks(BLOCK).enumerate() {
        let mut hits = 0u32;
        for &score in scores {
            hits += (score > least) as u32;
        }
        if hits == 0 {
            continue;
        }
        for (at, &score) in scores.iter().enumerate() {
            if score > least {
                kept.push(pack(score, first + block * BLOCK + at));
            }
        }
        if kept.len() >= 2 * k {
            least = cut(kept, k);
        }
    }
    cut(kept, k);
    kept.sort_unstable_by(|a, b| b.cmp(a));
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, columns, k) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 12713 };
    let scores = make_scores(rows, columns, &mut rng);
    let started = Instant::now();
    let mut top = Vec::with_capacity(rows * k);
    let mut kept = Vec::with_capacity(4 * k + BLOCK);
    let mut chosen = vec![0u32; columns];
    for row in scores.chunks_exact(columns) {
        top_row(row, k, &mut kept);
        for &entry in &kept {
            chosen[entry as u32 as usize] += 1;
        }
        top.extend_from_slice(&kept);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let value = |entry: u64| f32::from_bits((entry >> 32) as u32) as f64;
    let checksum = top.iter().fold(0, |sum, &entry| {
        (sum * 31 + entry as u32 as u64 + value(entry) as u64) % 1000000007
    });
    let mean = |at: usize| {
        let sum: f64 = top
            .iter()
            .skip(at)
            .step_by(k)
            .map(|&entry| value(entry))
            .sum();
        sum / rows as f64 / 16777216.0
    };
    println!(
        "topk_rows rows={rows} columns={columns} k={k} items={} most={} first={:.6} last={:.6} checksum={checksum}",
        chosen.iter().filter(|&&count| count > 0).count(),
        chosen.iter().max().unwrap(),
        mean(0),
        mean(k - 1)
    );
}
