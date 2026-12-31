//! The passes of the optimizer. Each changes the list of nodes in place and
//! gives the number of changes.

mod clean;
mod fuse;
mod rules;

use crate::graph::{Graph, Node, NodeId, Op, NONE};
use crate::text::Text;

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

    pub fn run(self, graph: &mut Graph) -> usize {
        match self {
            Pass::Fold => rebuild(graph, rules::fold),
            Pass::Simplify => rebuild(graph, rules::simplify),
            Pass::Layout => rebuild(graph, rules::layout),
            Pass::Cse => clean::share(graph),
            Pass::Dead => clean::remove_dead(graph),
            Pass::Fuse => fuse::fuse(graph),
        }
    }
}

/// Runs all passes until nothing changes. The text reports each round.
pub fn optimize(graph: &mut Graph) -> String {
    let mut report = Text::default();
    for round in 1..=MOST_ROUNDS {
        report.word("round ");
        report.number(round);
        let mut total = 0;
        for pass in ROUND {
            let changed = pass.run(graph);
            total += changed;
            report.word(" ");
            report.word(pass.name());
            report.word("=");
            report.number(changed);
        }
        report.word(" nodes=");
        report.number(graph.nodes.len());
        report.word("\n");
        if total == 0 {
            break;
        }
    }
    let fused = Pass::Fuse.run(graph);
    Pass::Dead.run(graph);
    report.word("fuse=");
    report.number(fused);
    report.word(" nodes=");
    report.number(graph.nodes.len());
    report.word("\n");
    report.into_string()
}

/// Makes the nodes anew. `rule` gets each node with its new inputs and may give
/// a node of the new list that stands for it.
fn rebuild(graph: &mut Graph, mut rule: impl FnMut(&mut Graph, &Node) -> Option<NodeId>) -> usize {
    let count = graph.nodes.len();
    let old = std::mem::replace(&mut graph.nodes, Vec::with_capacity(count + 16));
    let mut places: Vec<NodeId> = Vec::with_capacity(count);
    let mut changed = 0;
    for mut node in old {
        move_inputs(graph, &mut node, &places);
        let place = match rule(graph, &node) {
            Some(id) => {
                changed += 1;
                id
            }
            None => graph.push(node),
        };
        places.push(place);
    }
    move_outputs(graph, &places);
    changed
}

/// Replaces the inputs of an old node by the nodes that stand for them.
fn move_inputs(graph: &mut Graph, node: &mut Node, places: &[NodeId]) {
    if node.a != NONE {
        node.a = places[node.a as usize];
        if node.b != NONE {
            node.b = places[node.b as usize];
        }
    } else if let Op::Fused(program) = node.op {
        for input in &mut graph.fused[program as usize].inputs {
            *input = places[*input as usize];
        }
    }
}

fn move_outputs(graph: &mut Graph, places: &[NodeId]) {
    for output in &mut graph.outputs {
        output.node = places[output.node as usize];
    }
}
