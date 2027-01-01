//! Strongly connected components of a random directed graph, and the connected
//! parts and minimum spanning forest of the same edges without direction, with
//! petgraph's own algorithms.
use petgraph::algo::{connected_components, min_spanning_tree, tarjan_scc};
use petgraph::data::Element;
use petgraph::graph::{DiGraph, NodeIndex};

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
    let mut graph = DiGraph::<(), i64>::new();
    for _ in 0..nodes {
        graph.add_node(());
    }
    for _ in 0..count {
        let source = NodeIndex::new(rng.next() as usize % nodes);
        let target = NodeIndex::new(rng.next() as usize % nodes);
        graph.add_edge(source, target, rng.next() % 1000);
    }
    let strong = tarjan_scc(&graph);
    let largest = strong.iter().map(Vec::len).max().unwrap_or(0);
    let weight: i64 = min_spanning_tree(&graph)
        .map(|element| match element {
            Element::Edge { weight, .. } => weight,
            Element::Node { .. } => 0,
        })
        .sum();
    println!(
        "petgraph_components nodes={nodes} edges={count} strong={} largest={largest} \
         connected={} forest_weight={weight}",
        strong.len(),
        connected_components(&graph)
    );
}
