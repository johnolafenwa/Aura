//! Packs training samples of different lengths into fixed windows, so few tokens are padding.
//!
//! Sorts by counting, finds the first window with room in a tree of the largest rooms, and
//! writes the windows from one flat list of tokens.

const WINDOW: usize = 512;
const GROUP: usize = 20000;
const VOCABULARY: usize = 32000;

struct Rng {
    state: u64,
}

impl Rng {
    #[inline]
    fn next(&mut self) -> usize {
        let product = self.state * 48271;
        let folded = (product & 0x7fffffff) + (product >> 31);
        self.state = if folded >= 0x7fffffff {
            folded - 0x7fffffff
        } else {
            folded
        };
        self.state as usize
    }
}

#[derive(Default)]
struct Samples {
    tokens: Vec<i32>,
    /// Where each sample starts, and the end of the last one.
    starts: Vec<u32>,
}

impl Samples {
    fn fill(&mut self, count: usize, rng: &mut Rng) {
        self.tokens.clear();
        self.starts.clear();
        for _ in 0..count {
            self.starts.push(self.tokens.len() as u32);
            let limit = 32 << (rng.next() % 5);
            let length = 8 + rng.next() % (limit - 7);
            self.tokens
                .extend((0..length).map(|_| (1 + rng.next() % (VOCABULARY - 1)) as i32));
        }
        self.starts.push(self.tokens.len() as u32);
    }

    fn get(&self, number: u32) -> &[i32] {
        let number = number as usize;
        &self.tokens[self.starts[number] as usize..self.starts[number + 1] as usize]
    }

    /// The samples from the longest to the shortest.
    fn order(&self) -> Vec<u32> {
        let mut places = [0u32; WINDOW + 2];
        for pair in self.starts.windows(2) {
            places[WINDOW - (pair[1] - pair[0]) as usize + 1] += 1;
        }
        for i in 1..places.len() {
            places[i] += places[i - 1];
        }
        let mut order = vec![0; self.starts.len() - 1];
        for (number, pair) in self.starts.windows(2).enumerate() {
            let place = &mut places[WINDOW - (pair[1] - pair[0]) as usize];
            order[*place as usize] = number as u32;
            *place += 1;
        }
        order
    }
}

/// The window of each sample in `order`, and the number of windows.
fn pack(samples: &Samples, order: &[u32]) -> (Vec<u32>, usize) {
    let leaves = order.len().next_power_of_two();
    let mut rooms = vec![WINDOW as u32; leaves * 2];
    let mut windows = 0;
    let bins = order
        .iter()
        .map(|&number| {
            let length = samples.get(number).len() as u32;
            let mut node = 1;
            while node < leaves {
                node *= 2;
                node += (rooms[node] < length) as usize;
            }
            let bin = node - leaves;
            windows = windows.max(bin + 1);
            rooms[node] -= length;
            while node > 1 {
                node /= 2;
                let most = rooms[node * 2].max(rooms[node * 2 + 1]);
                if rooms[node] == most {
                    break;
                }
                rooms[node] = most;
            }
            bin as u32
        })
        .collect();
    (bins, windows)
}

#[derive(Default)]
struct Windows {
    tokens: Vec<i32>,
    positions: Vec<i32>,
    segments: Vec<i32>,
    used: Vec<(u32, i32)>,
}

impl Windows {
    fn build(&mut self, samples: &Samples, order: &[u32], bins: &[u32], windows: usize) {
        for list in [&mut self.tokens, &mut self.positions, &mut self.segments] {
            list.clear();
            list.resize(windows * WINDOW, 0);
        }
        self.used.clear();
        self.used.resize(windows, (0, 0));
        for (&number, &bin) in order.iter().zip(bins) {
            let tokens = samples.get(number);
            let (used, segment) = &mut self.used[bin as usize];
            let start = bin as usize * WINDOW + *used as usize;
            let range = start..start + tokens.len();
            *used += tokens.len() as u32;
            *segment += 1;
            self.tokens[range.clone()].copy_from_slice(tokens);
            for (position, value) in self.positions[range.clone()].iter_mut().zip(0..) {
                *position = value;
            }
            self.segments[range].fill(*segment);
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 306 };
    let mut samples = Samples::default();
    let mut windows = Windows::default();
    let (mut total, mut padding, mut most, mut pairs, mut checksum) = (0, 0, 0, 0, 0);
    for first in (0..count).step_by(GROUP) {
        samples.fill(GROUP.min(count - first), &mut rng);
        let order = samples.order();
        let (bins, used) = pack(&samples, &order);
        windows.build(&samples, &order, &bins, used);
        total += used;
        let rows = windows
            .tokens
            .as_chunks::<WINDOW>()
            .0
            .iter()
            .zip(windows.positions.as_chunks::<WINDOW>().0.iter())
            .zip(windows.segments.as_chunks::<WINDOW>().0.iter())
            .zip(&windows.used);
        for (((tokens, positions), segments), &(filled, last)) in rows {
            let filled = filled as usize;
            padding += WINDOW - filled;
            most = most.max(last);
            pairs += (positions.iter().sum::<i32>() as usize + filled) as u64;
            // A quarter of a window fits in 32 bits, whatever its tokens and positions.
            let mut sum = 0;
            for (tokens, positions) in tokens
                .as_chunks::<{ WINDOW / 4 }>()
                .0
                .iter()
                .zip(positions.as_chunks::<{ WINDOW / 4 }>().0)
            {
                sum += tokens
                    .iter()
                    .zip(positions)
                    .map(|(&token, &position)| token as u32 * (position as u32 + 1))
                    .sum::<u32>() as u64;
            }
            sum += segments
                .iter()
                .zip(0..)
                .map(|(&segment, i)| segment as u32 * i)
                .sum::<u32>() as u64;
            checksum = (checksum * 31 + sum) % 1000000007;
        }
    }
    let fill = 100.0 - 100.0 * padding as f64 / (total * WINDOW) as f64;
    println!(
        "sequence_packing samples={count} windows={total} fill={fill:.3} most={most} pairs={pairs} checksum={checksum}"
    );
}
