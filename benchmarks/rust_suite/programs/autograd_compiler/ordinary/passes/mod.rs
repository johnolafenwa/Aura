//! The passes of the optimizer. Each makes a new graph from the old one.

mod clean;
mod fold;
mod fuse;
mod layout;
mod simplify;

use std::fmt::Write;

use crate::graph::{Graph, Node, NodeId, Output};

#[derive(Clone, Copy, Debug)]
pub enum Pass {
    Fold,
    Simplify,
    Layout,
    Cse,
    Dead,
    Fuse,
}

const ROUND: [Pass; 5] = [
    Pass::Fold,
    Pass::Simplify,
    Pass::Layout,
    Pass::Cse,
    Pass::Dead,
];
const MOST_ROUNDS: usize = 10;

impl Pass {
    pub fn find(name: &str) -> Option<Pass> {
        ROUND
            .into_iter()
            .chain([Pass::Fuse])
            .find(|pass| pass.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Pass::Fold => "fold",
            Pass::Simplify => "simplify",
            Pass::Layout => "layout",
            Pass::Cse => "cse",
            Pass::Dead => "dead",
            Pass::Fuse => "fuse",
        }
    }

    /// The new graph and the number of changes.
    pub fn run(self, graph: Graph) -> (Graph, usize) {
        match self {
            Pass::Fold => rebuild(graph, fold::rule),
            Pass::Simplify => rebuild(graph, simplify::rule),
            Pass::Layout => rebuild(graph, layout::rule),
            Pass::Cse => clean::share(graph),
            Pass::Dead => clean::remove_dead(graph),
            Pass::Fuse => fuse::fuse(graph),
        }
    }
}

/// Runs all passes until nothing changes. The text reports each round.
pub fn optimize(mut graph: Graph) -> (Graph, String) {
    let mut report = String::new();
    for round in 1..=MOST_ROUNDS {
        let mut total = 0;
        write!(report, "round {round}").expect("a string takes any text");
        for pass in ROUND {
            let changed;
            (graph, changed) = pass.run(graph);
            total += changed;
            write!(report, " {}={changed}", pass.name()).expect("a string takes any text");
        }
        writeln!(report, " nodes={}", graph.nodes.len()).expect("a string takes any text");
        if total == 0 {
            break;
        }
    }
    let (fused, count) = Pass::Fuse.run(graph);
    let (graph, _) = Pass::Dead.run(fused);
    writeln!(report, "fuse={count} nodes={}", graph.nodes.len()).expect("a string takes any text");
    (graph, report)
}

/// Makes a new graph node by node. `rule` gets each node with its new inputs and
/// may give a node of the new graph that stands for it.
fn rebuild(
    old: Graph,
    mut rule: impl FnMut(&mut Graph, &Node) -> Option<NodeId>,
) -> (Graph, usize) {
    let mut new = Graph::new(&old.function);
    let mut places: Vec<NodeId> = Vec::with_capacity(old.nodes.len());
    let mut changed = 0;
    for mut node in old.nodes {
        for input in &mut node.inputs {
            *input = places[*input];
        }
        places.push(match rule(&mut new, &node) {
            Some(id) => {
                changed += 1;
                id
            }
            None => new.push(node),
        });
    }
    new.outputs = moved_outputs(old.outputs, &places);
    (new, changed)
}

/// The outputs of an old graph, where `places` has the new number of each node.
fn moved_outputs(mut outputs: Vec<Output>, places: &[NodeId]) -> Vec<Output> {
    for output in &mut outputs {
        output.node = places[output.node];
    }
    outputs
}
