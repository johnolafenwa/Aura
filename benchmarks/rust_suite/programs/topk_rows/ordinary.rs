//! Picks the best items for every person from a table of scores: the k largest of each
//! row in order, their places, and how the chosen items spread.
use std::cmp::Ordering;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::Instant;

const STEPS: i64 = 32768;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Every row holds different whole numbers, so that there are no ties.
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

struct Top {
    values: Vec<f32>,
    places: Vec<usize>,
}

struct Entry {
    score: f32,
    place: usize,
}

impl Ord for Entry {
    fn cmp(&self, other: &Entry) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then(self.place.cmp(&other.place))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Entry) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Entry {
    fn eq(&self, other: &Entry) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Entry {}

/// Keeps the k best of each row in a heap with the least of them on top.
fn top_rows(scores: &[f32], columns: usize, k: usize) -> Top {
    let mut top = Top {
        values: Vec::new(),
        places: Vec::new(),
    };
    for row in scores.chunks_exact(columns) {
        let mut best = BinaryHeap::with_capacity(k);
        for (place, &score) in row.iter().enumerate() {
            if best.len() < k {
                best.push(Reverse(Entry { score, place }));
            } else if let Some(mut least) = best.peek_mut() {
                if score > least.0.score {
                    *least = Reverse(Entry { score, place });
                }
            }
        }
        for Reverse(entry) in best.into_sorted_vec() {
            top.values.push(entry.score);
            top.places.push(entry.place);
        }
    }
    top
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
    let top = top_rows(&scores, columns, k);
    // How often each item was chosen.
    let mut chosen = vec![0; columns];
    for &place in &top.places {
        chosen[place] += 1;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let checksum = top
        .places
        .iter()
        .zip(&top.values)
        .fold(0, |sum, (&place, &value)| {
            (sum * 31 + place as i64 + value as i64) % 1000000007
        });
    let mean = |at: usize| {
        let values = top.values.iter().skip(at).step_by(k);
        values.map(|&value| value as f64).sum::<f64>() / rows as f64 / 16777216.0
    };
    println!(
        "topk_rows rows={rows} columns={columns} k={k} items={} most={} first={:.6} last={:.6} checksum={checksum}",
        chosen.iter().filter(|&&count| count > 0).count(),
        chosen.iter().max().unwrap(),
        mean(0),
        mean(k - 1)
    );
}
