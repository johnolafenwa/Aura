//! Shortest paths from several starts in a random graph and in a grid. petgraph's
//! compressed graph holds the edges of a node side by side, and one array holds
//! the distances where petgraph's own Dijkstra uses a hash table.
use petgraph::csr::Csr;
use petgraph::Directed;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const STARTS: usize = 8;

type Graph = Csr<(), u32, Directed>;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Csr takes sorted edges and one edge for each pair, so the lightest stays.
fn compress(nodes: usize, mut edges: Vec<(u32, u32, u32)>) -> Graph {
    edges.sort_unstable();
    edges.dedup_by_key(|edge| (edge.0, edge.1));
    let mut graph = Graph::from_sorted_edges(&edges).unwrap();
    while graph.node_count() < nodes {
        graph.add_node(());
    }
    graph
}

fn random_graph(nodes: usize, rng: &mut Rng) -> Graph {
    let mut edges = Vec::with_capacity(nodes * 10);
    for _ in 0..nodes * 5 {
        let a = (rng.next() as usize % nodes) as u32;
        let b = (rng.next() as usize % nodes) as u32;
        let weight = (1 + rng.next() % 100) as u32;
        edges.push((a, b, weight));
        edges.push((b, a, weight));
    }
    compress(nodes, edges)
}

fn grid_graph(side: usize, rng: &mut Rng) -> Graph {
    let mut edges = Vec::with_capacity(side * side * 4);
    for row in 0..side {
        for column in 0..side {
            let node = (row * side + column) as u32;
            let mut connect = |other: u32| {
                let weight = (1 + rng.next() % 10) as u32;
                edges.push((node, other, weight));
                edges.push((other, node, weight));
            };
            if row > 0 {
                connect(node - side as u32);
            }
            if column > 0 {
                connect(node - 1);
            }
        }
    }
    compress(side * side, edges)
}

fn total(graph: &Graph) -> (usize, i64, i64) {
    let mut reached = 0;
    let mut sum = 0;
    let mut farthest = 0;
    let mut best = vec![u32::MAX; graph.node_count()];
    let mut heap = BinaryHeap::with_capacity(graph.node_count());
    for start in 0..STARTS {
        let start = (start * graph.node_count() / STARTS) as u32;
        best.fill(u32::MAX);
        best[start as usize] = 0;
        // One integer holds the distance above the node, so one compare orders them.
        heap.push(Reverse(start as u64));
        while let Some(Reverse(entry)) = heap.pop() {
            let (distance, node) = ((entry >> 32) as u32, entry as u32);
            if distance > best[node as usize] {
                continue;
            }
            for (&target, &weight) in graph
                .neighbors_slice(node)
                .iter()
                .zip(graph.edges_slice(node))
            {
                let next = distance + weight;
                let slot = &mut best[target as usize];
                if next < *slot {
                    *slot = next;
                    heap.push(Reverse((next as u64) << 32 | target as u64));
                }
            }
        }
        for &distance in best.iter().filter(|distance| **distance != u32::MAX) {
            reached += 1;
            sum += distance as i64;
            farthest = farthest.max(distance as i64);
        }
    }
    (reached, sum, farthest)
}

fn main() {
    let nodes: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let side: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 71 };
    let (reached, sum, farthest) = total(&random_graph(nodes, &mut rng));
    let (grid_reached, grid_sum, grid_farthest) = total(&grid_graph(side, &mut rng));
    println!(
        "petgraph_dijkstra nodes={nodes} reached={reached} sum={sum} farthest={farthest} \
         side={side} grid_reached={grid_reached} grid_sum={grid_sum} grid_farthest={grid_farthest}"
    );
}
