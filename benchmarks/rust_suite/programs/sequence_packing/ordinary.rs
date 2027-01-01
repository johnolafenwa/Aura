//! Packs training samples of different lengths into fixed windows, so few tokens are padding.
//!
//! Within each group the longest samples are placed first, each in the first window with
//! room. Every window then gets token ids, positions that restart at each sample, and the
//! number of the sample that each token belongs to, which an attention mask needs.
use std::cmp::Reverse;

const WINDOW: usize = 512;
const GROUP: usize = 20000;
const VOCABULARY: usize = 32000;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

/// Short samples are common, and some fill a whole window.
fn make_sample(rng: &mut Rng) -> Vec<i32> {
    let limit = 32 << (rng.next() % 5);
    let length = 8 + rng.next() % (limit - 7);
    (0..length)
        .map(|_| (1 + rng.next() % (VOCABULARY - 1)) as i32)
        .collect()
}

struct Bin {
    room: usize,
    members: Vec<usize>,
}

/// First-fit decreasing. Samples of the same length keep their order.
fn pack(samples: &[Vec<i32>]) -> Vec<Bin> {
    let mut order: Vec<usize> = (0..samples.len()).collect();
    order.sort_by_key(|&number| Reverse(samples[number].len()));
    let mut bins: Vec<Bin> = Vec::new();
    for number in order {
        let length = samples[number].len();
        if let Some(bin) = bins.iter_mut().find(|bin| bin.room >= length) {
            bin.room -= length;
            bin.members.push(number);
        } else {
            bins.push(Bin {
                room: WINDOW - length,
                members: vec![number],
            });
        }
    }
    bins
}

#[derive(Default)]
struct Window {
    tokens: Vec<i32>,
    positions: Vec<i32>,
    segments: Vec<i32>,
}

fn build_window(bin: &Bin, samples: &[Vec<i32>]) -> Window {
    let mut window = Window::default();
    for (segment, &number) in bin.members.iter().enumerate() {
        for (position, &token) in samples[number].iter().enumerate() {
            window.tokens.push(token);
            window.positions.push(position as i32);
            window.segments.push(segment as i32 + 1);
        }
    }
    window.tokens.resize(WINDOW, 0);
    window.positions.resize(WINDOW, 0);
    window.segments.resize(WINDOW, 0);
    window
}

#[derive(Default)]
struct Totals {
    windows: usize,
    padding: usize,
    most: i64,
    pairs: i64,
    checksum: i64,
}

impl Totals {
    /// Counts the pairs of tokens that may attend to each other, as well as the checksum.
    fn add(&mut self, window: &Window) {
        let mut sum = 0;
        for i in 0..WINDOW {
            let segment = window.segments[i] as i64;
            let position = window.positions[i] as i64;
            if segment == 0 {
                self.padding += 1;
            } else {
                self.pairs += position + 1;
                self.most = self.most.max(segment);
            }
            sum += window.tokens[i] as i64 * (position + 1) + segment * i as i64;
        }
        self.windows += 1;
        self.checksum = (self.checksum * 31 + sum) % 1000000007;
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 306 };
    let mut totals = Totals::default();
    for first in (0..count).step_by(GROUP) {
        let samples: Vec<Vec<i32>> = (0..GROUP.min(count - first))
            .map(|_| make_sample(&mut rng))
            .collect();
        for bin in pack(&samples) {
            totals.add(&build_window(&bin, &samples));
        }
    }
    let fill = 100.0 - 100.0 * totals.padding as f64 / (totals.windows * WINDOW) as f64;
    println!(
        "sequence_packing samples={count} windows={} fill={fill:.3} most={} pairs={} checksum={}",
        totals.windows, totals.most, totals.pairs, totals.checksum
    );
}
