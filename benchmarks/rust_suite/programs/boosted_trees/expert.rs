//! Learns to predict prices of flats with gradient boosted trees. Every number is first put
//! in one of 32 bins, so that a split is found from sums for each bin.
//!
//! The eight bins of a row lie together. Sums are only added up for the smaller child, and
//! those of the larger one follow by subtraction. Rows are split inside one array.

const BINS: usize = 32;
const FEATURES: usize = 8;
const SPEED: f64 = 0.2;
const SHRINK: f64 = 1.0;
const LEAST_ROWS: f64 = 5.0;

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

struct Flats {
    /// One list of values for each feature.
    columns: Vec<Vec<f64>>,
    prices: Vec<f64>,
}

/// The price follows from a few of the features, with steps and pairs that work together.
fn make_flats(count: usize, rng: &mut Rng) -> Flats {
    let mut columns = vec![Vec::new(); FEATURES];
    let mut prices = Vec::with_capacity(count);
    for row in 0..count {
        for (feature, column) in columns.iter_mut().enumerate() {
            let value = rng.unit();
            column.push(if feature % 2 == 1 {
                value * value
            } else {
                value
            });
        }
        let size = columns[0][row];
        let distance = columns[1][row];
        let age = columns[2][row];
        let floor = columns[3][row];
        let mut price = 3.0 * size - 2.0 * distance + (rng.unit() - 0.5) * 0.4;
        if age > 0.7 && size < 0.5 {
            price -= 1.0;
        }
        if floor > 0.4 {
            price += (6.0 * size).sin();
        }
        prices.push(price);
    }
    Flats { columns, prices }
}

/// The values between the bins, so that every bin gets about as many of the rows.
fn find_edges(values: &[f64]) -> Vec<f64> {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    (1..BINS)
        .map(|bin| ordered[ordered.len() * bin / BINS])
        .collect()
}

/// The bins of one row.
type Bins = [u8; FEATURES];

/// Rows with a bin up to `bin` go to the left child, and the others to the right child after
/// it. All rows of a leaf go to the leaf itself, so that a search can walk on past it.
#[derive(Clone, Copy)]
struct Node {
    feature: u8,
    bin: u8,
    left: u32,
    value: f64,
}

#[derive(Clone, Copy, Default)]
struct Total {
    slope: f64,
    rows: f64,
}

type Totals = [[Total; BINS]; FEATURES];

/// What a node is worth when all its rows get the best single value.
fn worth(slope: f64, rows: f64) -> f64 {
    slope * slope / (rows + SHRINK)
}

/// The sums of the slopes for each bin of each feature.
fn add_up(bins: &[Bins], slopes: &[f64], rows: &[u32]) -> Box<Totals> {
    let mut totals = Box::new([[Total::default(); BINS]; FEATURES]);
    for &row in rows {
        let slope = slopes[row as usize];
        for (totals, &bin) in totals.iter_mut().zip(&bins[row as usize]) {
            let total = &mut totals[bin as usize % BINS];
            total.slope += slope;
            total.rows += 1.0;
        }
    }
    totals
}

/// Takes the sums of one child from those of its parent, which leaves the other child.
fn subtract(totals: &mut Totals, others: &Totals) {
    for (total, other) in totals
        .as_flattened_mut()
        .iter_mut()
        .zip(others.as_flattened())
    {
        total.rows -= other.rows;
        // Without rows the sum has to be exactly zero, or an empty bin could win.
        total.slope = if total.rows == 0.0 {
            0.0
        } else {
            total.slope - other.slope
        };
    }
}

/// Tries every bin of every feature as the place to split. Returns the feature and the last
/// bin of the left side.
fn find_split(totals: &Totals) -> Option<(usize, u8)> {
    let mut best = None;
    let mut most = 0.000001;
    let all: f64 = totals[0].iter().map(|total| total.slope).sum();
    let rows: f64 = totals[0].iter().map(|total| total.rows).sum();
    let whole = worth(all, rows);
    for (feature, totals) in totals.iter().enumerate() {
        let mut slope = 0.0;
        let mut count = 0.0;
        for (bin, total) in totals[..BINS - 1].iter().enumerate() {
            slope += total.slope;
            count += total.rows;
            if count >= LEAST_ROWS && rows - count >= LEAST_ROWS {
                let gain = worth(slope, count) + worth(all - slope, rows - count) - whole;
                if gain > most {
                    most = gain;
                    best = Some((feature, bin as u8));
                }
            }
        }
    }
    best
}

struct Tree<'a> {
    bins: &'a [Bins],
    slopes: Vec<f64>,
    nodes: Vec<Node>,
    /// Room for the rows of a right child while its parent is split.
    aside: Vec<u32>,
}

impl Tree<'_> {
    fn add_leaf(&mut self) {
        self.nodes.push(Node {
            feature: 0,
            bin: u8::MAX,
            left: self.nodes.len() as u32,
            value: 0.0,
        });
    }

    /// Moves the rows of the left child to the front. Returns how many there are.
    fn part(&mut self, rows: &mut [u32], feature: usize, bin: u8) -> usize {
        self.aside.resize(rows.len(), 0);
        let (mut lower, mut upper) = (0, 0);
        for at in 0..rows.len() {
            let row = rows[at];
            let is_lower = self.bins[row as usize][feature] <= bin;
            rows[lower] = row;
            self.aside[upper] = row;
            lower += is_lower as usize;
            upper += !is_lower as usize;
        }
        rows[lower..].copy_from_slice(&self.aside[..upper]);
        lower
    }

    /// Splits the rows until the tree is deep enough, and changes the guesses of its
    /// leaves. Nodes that can split come with their sums.
    fn grow(
        &mut self,
        place: usize,
        rows: &mut [u32],
        totals: Option<Box<Totals>>,
        depth: usize,
        guesses: &mut [f64],
    ) {
        if let Some(mut totals) = totals {
            if let Some((feature, bin)) = find_split(&totals) {
                let middle = self.part(rows, feature, bin);
                let left = self.nodes.len();
                self.nodes[place] = Node {
                    feature: feature as u8,
                    bin,
                    left: left as u32,
                    value: 0.0,
                };
                self.add_leaf();
                self.add_leaf();
                let (lower, upper) = rows.split_at_mut(middle);
                let mut sums = (None, None);
                if depth > 1 {
                    let left_is_small = lower.len() <= upper.len();
                    let small = if left_is_small { &*lower } else { &*upper };
                    let small = add_up(self.bins, &self.slopes, small);
                    subtract(&mut totals, &small);
                    sums = if left_is_small {
                        (Some(small), Some(totals))
                    } else {
                        (Some(totals), Some(small))
                    };
                }
                self.grow(left, lower, sums.0, depth - 1, guesses);
                self.grow(left + 1, upper, sums.1, depth - 1, guesses);
                return;
            }
        }
        let slope: f64 = rows.iter().map(|&row| self.slopes[row as usize]).sum();
        let value = SPEED * slope / (rows.len() as f64 + SHRINK);
        self.nodes[place].value = value;
        for &row in &*rows {
            guesses[row as usize] += value;
        }
    }

    fn predict(&self, bins: &Bins, depth: usize) -> f64 {
        let mut node = &self.nodes[0];
        for _ in 0..depth {
            let step = bins[node.feature as usize % FEATURES] > node.bin;
            node = &self.nodes[node.left as usize + step as usize];
        }
        node.value
    }
}

fn distance(guesses: &[f64], prices: &[f64]) -> f64 {
    let pairs = guesses.iter().zip(prices);
    let total: f64 = pairs.map(|(guess, price)| (guess - price).powi(2)).sum();
    (total / prices.len() as f64).sqrt()
}

fn put_in_bins(flats: &Flats, edges: &[Vec<f64>]) -> Vec<Bins> {
    let mut bins = vec![[0; FEATURES]; flats.prices.len()];
    for (feature, (column, edges)) in flats.columns.iter().zip(edges).enumerate() {
        for (bins, value) in bins.iter_mut().zip(column) {
            bins[feature] = edges.iter().map(|edge| (edge <= value) as u8).sum();
        }
    }
    bins
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, tree_count, depth) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 26017 };
    let training = make_flats(count, &mut rng);
    let tests = make_flats(count / 4, &mut rng);
    let edges: Vec<Vec<f64>> = training
        .columns
        .iter()
        .map(|column| find_edges(column))
        .collect();
    let bins = put_in_bins(&training, &edges);
    let test_bins = put_in_bins(&tests, &edges);
    let average = training.prices.iter().sum::<f64>() / count as f64;
    let mut guesses = vec![average; count];
    let mut test_guesses = vec![average; tests.prices.len()];
    let before = distance(&test_guesses, &tests.prices);
    let mut rows: Vec<u32> = Vec::with_capacity(count);
    let mut nodes = 0;
    let mut tree = Tree {
        bins: &bins,
        slopes: vec![0.0; count],
        nodes: Vec::new(),
        aside: Vec::new(),
    };
    for _ in 0..tree_count {
        for (slope, (price, guess)) in tree
            .slopes
            .iter_mut()
            .zip(training.prices.iter().zip(&guesses))
        {
            *slope = price - guess;
        }
        // In their first order, so that memory is read from front to back.
        rows.clear();
        rows.extend(0..count as u32);
        tree.nodes.clear();
        tree.add_leaf();
        let totals = (depth > 0).then(|| add_up(&bins, &tree.slopes, &rows));
        tree.grow(0, &mut rows, totals, depth, &mut guesses);
        for (guess, bins) in test_guesses.iter_mut().zip(&test_bins) {
            *guess += tree.predict(bins, depth);
        }
        nodes += tree.nodes.len();
    }
    println!(
        "boosted_trees rows={count} trees={tree_count} depth={depth} nodes={nodes} before={before:.5} fit={:.5} after={:.5}",
        distance(&guesses, &training.prices),
        distance(&test_guesses, &tests.prices)
    );
}
