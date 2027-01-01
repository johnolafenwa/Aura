//! Passes messages over a graph, as graph neural networks do: every link sends a vector
//! to a node, and each node takes the mean and the maximum of what it received.
use std::time::Instant;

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

struct Graph {
    nodes: usize,
    sources: Vec<usize>,
    targets: Vec<usize>,
    /// How strong each link is.
    weights: Vec<f32>,
}

/// Nodes with low numbers have more links. Some nodes receive nothing.
fn make_graph(nodes: usize, links: usize, rng: &mut Rng) -> Graph {
    let mut graph = Graph {
        nodes,
        sources: Vec::new(),
        targets: Vec::new(),
        weights: Vec::new(),
    };
    for _ in 0..links {
        let limit = 1 + rng.next() as usize % nodes;
        graph.sources.push(rng.next() as usize % nodes);
        graph.targets.push(rng.next() as usize % limit);
        graph.weights.push((rng.unit() * 2.0 - 0.5) as f32);
    }
    graph
}

/// The vector that each link carries: its source's vector times its weight.
fn messages(graph: &Graph, x: &[f32], size: usize) -> Vec<f32> {
    let mut result = Vec::with_capacity(graph.sources.len() * size);
    for (&source, weight) in graph.sources.iter().zip(&graph.weights) {
        let row = &x[source * size..(source + 1) * size];
        result.extend(row.iter().map(|value| value * weight));
    }
    result
}

struct Reduced {
    sums: Vec<f32>,
    largest: Vec<f32>,
    counts: Vec<usize>,
}

/// Reduces the rows by group. A group without rows has zeros.
fn scatter(rows: &[f32], size: usize, groups: &[usize], count: usize) -> Reduced {
    let mut sums = vec![0.0; count * size];
    let mut largest = vec![f32::NEG_INFINITY; count * size];
    let mut counts = vec![0; count];
    for (row, &group) in rows.chunks_exact(size).zip(groups) {
        counts[group] += 1;
        let place = group * size..(group + 1) * size;
        let sums = &mut sums[place.clone()];
        for ((sum, largest), &value) in sums.iter_mut().zip(&mut largest[place]).zip(row) {
            *sum += value;
            *largest = largest.max(value);
        }
    }
    for (row, &count) in largest.chunks_exact_mut(size).zip(&counts) {
        if count == 0 {
            row.fill(0.0);
        }
    }
    Reduced {
        sums,
        largest,
        counts,
    }
}

/// Mixes each node's own vector with what it received.
fn update(x: &[f32], size: usize, reduced: &Reduced) -> Vec<f32> {
    let mut result = Vec::with_capacity(x.len());
    for (node, row) in x.chunks_exact(size).enumerate() {
        let share = (0.3 / reduced.counts[node].max(1) as f64) as f32;
        let place = node * size..(node + 1) * size;
        let received = reduced.sums[place.clone()]
            .iter()
            .zip(&reduced.largest[place]);
        result.extend(
            row.iter()
                .zip(received)
                .map(|(value, (sum, largest))| 0.5 * value + share * sum + 0.3 * largest),
        );
    }
    result
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (nodes, links, size, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 15073 };
    let graph = make_graph(nodes, links, &mut rng);
    let mut x = numbers(nodes * size, 2.0, &mut rng);
    let started = Instant::now();
    let mut most = 0;
    let mut alone = 0;
    for _ in 0..rounds {
        let sent = messages(&graph, &x, size);
        let reduced = scatter(&sent, size, &graph.targets, graph.nodes);
        most = *reduced.counts.iter().max().unwrap();
        alone = reduced.counts.iter().filter(|&&count| count == 0).count();
        x = update(&x, size, &reduced);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let mean = x.iter().map(|&value| value as f64).sum::<f64>() / x.len() as f64;
    let square = x.iter().map(|value| (value * value) as f64).sum::<f64>() / x.len() as f64;
    let peak = x.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
    println!(
        "scatter_reduce nodes={nodes} links={links} size={size} most={most} alone={alone} mean={mean:.5} square={square:.5} peak={peak:.4}"
    );
}
