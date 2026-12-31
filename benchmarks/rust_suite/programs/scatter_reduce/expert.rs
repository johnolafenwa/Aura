//! Passes messages over a graph, as graph neural networks do: every link sends a vector
//! to a node, and each node takes the mean and the maximum of what it received.
//!
//! The links are sorted by target once, with a counting sort. Then each node is finished
//! in two small rows, no message is stored, and later sources are fetched early.
use multiversion::multiversion;
use std::time::Instant;

/// How many links ahead a source is fetched.
const AHEAD: usize = 8;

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

/// The links of target t are those from starts[t] to starts[t + 1].
struct Graph {
    starts: Vec<u32>,
    links: Vec<(u32, f32)>,
}

impl Graph {
    fn new(nodes: usize, links: &[(u32, u32, f32)]) -> Graph {
        let mut starts = vec![0u32; nodes + 1];
        for (_, target, _) in links {
            starts[*target as usize + 1] += 1;
        }
        for node in 0..nodes {
            starts[node + 1] += starts[node];
        }
        let mut next = starts.clone();
        let mut sorted = vec![(0, 0.0); links.len()];
        for (source, target, weight) in links {
            let place = &mut next[*target as usize];
            sorted[*place as usize] = (*source, *weight);
            *place += 1;
        }
        Graph {
            starts,
            links: sorted,
        }
    }
}

fn fetch(x: &[f32], from: usize, size: usize) {
    #[cfg(target_arch = "x86_64")]
    for line in x[from..from + size].chunks(16) {
        use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
        // SAFETY: a prefetch reads nothing, and the address is inside of x.
        unsafe { _mm_prefetch::<_MM_HINT_T0>(line.as_ptr().cast()) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (x, from, size);
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn round(graph: &Graph, x: &[f32], next: &mut [f32], size: usize) {
    let mut sums = vec![0.0f32; size];
    let mut largest = vec![0.0f32; size];
    for (node, next) in next.chunks_exact_mut(size).enumerate() {
        let own = &x[node * size..][..size];
        let range = graph.starts[node] as usize..graph.starts[node + 1] as usize;
        if range.is_empty() {
            for (next, own) in next.iter_mut().zip(own) {
                *next = 0.5 * own;
            }
            continue;
        }
        sums.fill(0.0);
        largest.fill(f32::NEG_INFINITY);
        for link in range.clone() {
            if let Some((source, _)) = graph.links.get(link + AHEAD) {
                fetch(x, *source as usize * size, size);
            }
            let (source, weight) = graph.links[link];
            let row = &x[source as usize * size..][..size];
            for ((sum, largest), value) in sums.iter_mut().zip(&mut largest).zip(row) {
                let value = value * weight;
                *sum += value;
                *largest = if value > *largest { value } else { *largest };
            }
        }
        let share = 0.3 / range.len() as f32;
        for (((next, own), sum), largest) in next.iter_mut().zip(own).zip(&sums).zip(&largest) {
            *next = 0.5 * own + share * sum + 0.3 * largest;
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (nodes, links, size, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 15073 };
    let list: Vec<(u32, u32, f32)> = (0..links)
        .map(|_| {
            let limit = 1 + rng.next() as usize % nodes;
            let source = rng.next() as usize % nodes;
            let target = rng.next() as usize % limit;
            let weight = (rng.unit() * 2.0 - 0.5) as f32;
            (source as u32, target as u32, weight)
        })
        .collect();
    let mut x = numbers(nodes * size, 2.0, &mut rng);
    let started = Instant::now();
    let graph = Graph::new(nodes, &list);
    let mut next = vec![0.0; x.len()];
    for _ in 0..rounds {
        round(&graph, &x, &mut next, size);
        std::mem::swap(&mut x, &mut next);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let counts = graph.starts.windows(2).map(|pair| pair[1] - pair[0]);
    let (mut mean, mut square, mut peak) = (0.0, 0.0, f32::NEG_INFINITY);
    for &value in &x {
        mean += value as f64;
        square += (value * value) as f64;
        peak = peak.max(value);
    }
    println!(
        "scatter_reduce nodes={nodes} links={links} size={size} most={} alone={} mean={:.5} square={:.5} peak={peak:.4}",
        counts.clone().max().unwrap(),
        counts.filter(|&count| count == 0).count(),
        mean / x.len() as f64,
        square / x.len() as f64
    );
}
