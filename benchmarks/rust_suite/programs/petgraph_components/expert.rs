//! Strongly connected components of a random directed graph, and the connected
//! parts and minimum spanning forest of the same edges without direction.
//! petgraph's reusable Tarjan state runs over its compressed graph, and Kruskal's
//! algorithm sorts packed edges and joins them in petgraph's union-find.
use petgraph::algo::TarjanScc;
use petgraph::csr::Csr;
use petgraph::unionfind::UnionFind;
use petgraph::Directed;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn main() {
    let nodes: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let count = nodes * 3 / 2;
    let mut rng = Rng { state: 83 };
    let mut edges = Vec::with_capacity(count);
    for _ in 0..count {
        let source = (rng.next() as usize % nodes) as u32;
        let target = (rng.next() as usize % nodes) as u32;
        edges.push(((rng.next() % 1000) as u32, source, target));
    }

    let mut pairs: Vec<(u32, u32)> = edges.iter().map(|edge| (edge.1, edge.2)).collect();
    pairs.sort_unstable();
    pairs.dedup();
    let mut graph = Csr::<(), (), Directed>::from_sorted_edges(&pairs).unwrap();
    while graph.node_count() < nodes {
        graph.add_node(());
    }
    let mut strong = 0;
    let mut largest = 0;
    TarjanScc::new().run(&graph, |members| {
        strong += 1;
        largest = largest.max(members.len());
    });

    edges.sort_unstable_by_key(|edge| edge.0);
    let mut sets = UnionFind::<u32>::new(nodes);
    let mut connected = nodes;
    let mut weight = 0u64;
    for &(cost, source, target) in &edges {
        if sets.union(source, target) {
            connected -= 1;
            weight += cost as u64;
        }
    }
    println!(
        "petgraph_components nodes={nodes} edges={count} strong={strong} largest={largest} \
         connected={connected} forest_weight={weight}"
    );
}
