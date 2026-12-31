//! Shares equal nodes and removes those that nothing needs.

use std::collections::HashMap;

use super::{moved_outputs, rebuild};
use crate::graph::{Graph, NodeId, Op};

/// Makes nodes that compute the same thing one node.
pub fn share(graph: Graph) -> (Graph, usize) {
    let mut known: HashMap<String, NodeId> = HashMap::new();
    rebuild(graph, |new, node| {
        // The text of a node names everything that it computes.
        let text = match &node.op {
            Op::Binary(operation) if operation.commutes() => {
                let mut sorted = node.clone();
                sorted.inputs.sort_unstable();
                sorted.to_string()
            }
            _ => node.to_string(),
        };
        let next = new.nodes.len();
        let first = *known.entry(text).or_insert(next);
        (first != next).then_some(first)
    })
}

/// Removes the nodes that no output needs, except inputs.
pub fn remove_dead(graph: Graph) -> (Graph, usize) {
    let mut used = vec![false; graph.nodes.len()];
    for output in &graph.outputs {
        used[output.node] = true;
    }
    for (id, node) in graph.nodes.iter().enumerate().rev() {
        if used[id] {
            for &input in &node.inputs {
                used[input] = true;
            }
        }
    }
    let count = graph.nodes.len();
    let mut new = Graph::new(&graph.function);
    let mut places = vec![0; count];
    for (id, mut node) in graph.nodes.into_iter().enumerate() {
        if used[id] || matches!(node.op, Op::Input(_)) {
            for input in &mut node.inputs {
                *input = places[*input];
            }
            places[id] = new.push(node);
        }
    }
    new.outputs = moved_outputs(graph.outputs, &places);
    let removed = count - new.nodes.len();
    (new, removed)
}
