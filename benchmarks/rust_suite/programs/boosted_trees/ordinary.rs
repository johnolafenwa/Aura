//! Learns to predict prices of flats with gradient boosted trees. Every number is first put
//! in one of 32 bins, so that a split is found from sums for each bin.

const BINS: usize = 32;
const FEATURES: usize = 8;
const SPEED: f64 = 0.2;
const SHRINK: f64 = 1.0;
const LEAST_ROWS: usize = 5;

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

enum Node {
    Leaf(f64),
    /// Rows with a bin up to `bin` go to the left child, and the others to the right child
    /// after it.
    Split {
        feature: usize,
        bin: u8,
        left: usize,
    },
}

#[derive(Clone, Copy, Default)]
struct Total {
    slope: f64,
    rows: usize,
}

/// What a node is worth when all its rows get the best single value.
fn worth(slope: f64, rows: usize) -> f64 {
    slope * slope / (rows as f64 + SHRINK)
}

/// Tries every bin of every feature as the place to split these rows. Returns the feature
/// and the last bin of the left side.
fn find_split(bins: &[Vec<u8>], slopes: &[f64], rows: &[usize]) -> Option<(usize, u8)> {
    let mut best = None;
    let mut most = 0.000001;
    let all: f64 = rows.iter().map(|&row| slopes[row]).sum();
    let whole = worth(all, rows.len());
    for (feature, column) in bins.iter().enumerate() {
        let mut totals = [Total::default(); BINS];
        for &row in rows {
            let total = &mut totals[column[row] as usize];
            total.slope += slopes[row];
            total.rows += 1;
        }
        let mut slope = 0.0;
        let mut count = 0;
        for (bin, total) in totals[..BINS - 1].iter().enumerate() {
            slope += total.slope;
            count += total.rows;
            let others = rows.len() - count;
            if count >= LEAST_ROWS && others >= LEAST_ROWS {
                let gain = worth(slope, count) + worth(all - slope, others) - whole;
                if gain > most {
                    most = gain;
                    best = Some((feature, bin as u8));
                }
            }
        }
    }
    best
}

struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    /// Splits the rows until the tree is deep enough, and changes the guesses of its leaves.
    fn grow(
        &mut self,
        place: usize,
        bins: &[Vec<u8>],
        slopes: &[f64],
        rows: &[usize],
        depth: usize,
        guesses: &mut [f64],
    ) {
        if depth > 0 {
            if let Some((feature, bin)) = find_split(bins, slopes, rows) {
                let column = &bins[feature];
                let (lower, upper): (Vec<usize>, Vec<usize>) =
                    rows.iter().partition(|&&row| column[row] <= bin);
                let left = self.nodes.len();
                self.nodes[place] = Node::Split { feature, bin, left };
                self.nodes.push(Node::Leaf(0.0));
                self.nodes.push(Node::Leaf(0.0));
                self.grow(left, bins, slopes, &lower, depth - 1, guesses);
                self.grow(left + 1, bins, slopes, &upper, depth - 1, guesses);
                return;
            }
        }
        let slope: f64 = rows.iter().map(|&row| slopes[row]).sum();
        let value = SPEED * slope / (rows.len() as f64 + SHRINK);
        self.nodes[place] = Node::Leaf(value);
        for &row in rows {
            guesses[row] += value;
        }
    }

    fn predict(&self, bins: &[Vec<u8>], row: usize) -> f64 {
        let mut place = 0;
        loop {
            match self.nodes[place] {
                Node::Leaf(value) => return value,
                Node::Split { feature, bin, left } => {
                    place = left + (bins[feature][row] > bin) as usize;
                }
            }
        }
    }
}

fn distance(guesses: &[f64], prices: &[f64]) -> f64 {
    let pairs = guesses.iter().zip(prices);
    let total: f64 = pairs.map(|(guess, price)| (guess - price).powi(2)).sum();
    (total / prices.len() as f64).sqrt()
}

fn put_in_bins(flats: &Flats, edges: &[Vec<f64>]) -> Vec<Vec<u8>> {
    let columns = flats.columns.iter().zip(edges);
    columns
        .map(|(column, edges)| {
            let bin = |value: &f64| edges.partition_point(|edge| edge <= value) as u8;
            column.iter().map(bin).collect()
        })
        .collect()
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
    let rows: Vec<usize> = (0..count).collect();
    let mut nodes = 0;
    for _ in 0..tree_count {
        let pairs = training.prices.iter().zip(&guesses);
        let slopes: Vec<f64> = pairs.map(|(price, guess)| price - guess).collect();
        let mut tree = Tree {
            nodes: vec![Node::Leaf(0.0)],
        };
        tree.grow(0, &bins, &slopes, &rows, depth, &mut guesses);
        for (row, guess) in test_guesses.iter_mut().enumerate() {
            *guess += tree.predict(&test_bins, row);
        }
        nodes += tree.nodes.len();
    }
    println!(
        "boosted_trees rows={count} trees={tree_count} depth={depth} nodes={nodes} before={before:.5} fit={:.5} after={:.5}",
        distance(&guesses, &training.prices),
        distance(&test_guesses, &tests.prices)
    );
}
