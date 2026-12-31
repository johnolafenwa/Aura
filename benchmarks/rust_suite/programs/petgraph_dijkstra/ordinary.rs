//! Shortest paths from several starts in a random graph and in a grid, with
//! petgraph's Dijkstra as its documentation shows it. The two graphs are those of
//! petgraph's own benchmark with seeded weights.
use petgraph::algo::dijkstra;
use petgraph::graph::{NodeIndex, UnGraph};

const STARTS: usize = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn random_graph(nodes: usize, rng: &mut Rng) -> UnGraph<(), i64> {
    let mut graph = UnGraph::new_undirected();
    for _ in 0..nodes {
        graph.add_node(());
    }
    for _ in 0..nodes * 5 {
        let a = NodeIndex::new(rng.next() as usize % nodes);
        let b = NodeIndex::new(rng.next() as usize % nodes);
        graph.add_edge(a, b, 1 + rng.next() % 100);
    }
    graph
}

fn grid_graph(side: usize, rng: &mut Rng) -> UnGraph<(), i64> {
    let mut graph = UnGraph::new_undirected();
    for _ in 0..side * side {
        graph.add_node(());
    }
    for row in 0..side {
        for column in 0..side {
            let node = NodeIndex::new(row * side + column);
            if row > 0 {
                graph.add_edge(
                    node,
                    NodeIndex::new(node.index() - side),
                    1 + rng.next() % 10,
                );
            }
            if column > 0 {
                graph.add_edge(node, NodeIndex::new(node.index() - 1), 1 + rng.next() % 10);
            }
        }
    }
    graph
}

fn total(graph: &UnGraph<(), i64>) -> (usize, i64, i64) {
    let mut reached = 0;
    let mut sum = 0;
    let mut farthest = 0;
    for start in 0..STARTS {
        let start = NodeIndex::new(start * graph.node_count() / STARTS);
        for distance in dijkstra(graph, start, None, |edge| *edge.weight()).into_values() {
            reached += 1;
            sum += distance;
            farthest = farthest.max(distance);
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
