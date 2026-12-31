//! Joins operations on each element into small programs.

use super::moved_outputs;
use crate::graph::{Graph, Node, NodeId, Op, Operand, Step};

pub fn fuse(graph: Graph) -> (Graph, usize) {
    let groups = groups(&graph);
    let mut fused_nodes: Vec<Option<Node>> = groups
        .iter()
        .map(|group| {
            let root = &graph.nodes[*group.last()?];
            let fits = group.len() > 1 || reads_constant(&graph, root);
            fits.then(|| fused(&graph, group))
        })
        .collect();
    let mut new = Graph::new(&graph.function);
    let mut places = vec![0; graph.nodes.len()];
    let mut changed = 0;
    for (id, old) in graph.nodes.into_iter().enumerate() {
        let mut node = match fused_nodes[id].take() {
            Some(node) => {
                changed += 1;
                node
            }
            // It joined a later node.
            None if groups[id].is_empty() && old.op.is_simple() => continue,
            None => old,
        };
        for input in &mut node.inputs {
            *input = places[*input];
        }
        places[id] = new.push(node);
    }
    new.outputs = moved_outputs(graph.outputs, &places);
    (new, changed)
}

/// The group of each root in ascending order, and nothing for other nodes.
fn groups(graph: &Graph) -> Vec<Vec<NodeId>> {
    let count = graph.nodes.len();
    let mut readers: Vec<Vec<NodeId>> = vec![Vec::new(); count];
    for (id, node) in graph.nodes.iter().enumerate() {
        for &input in &node.inputs {
            if readers[input].last() != Some(&id) {
                readers[input].push(id);
            }
        }
    }
    let mut is_output = vec![false; count];
    for output in &graph.outputs {
        is_output[output.node] = true;
    }
    let mut roots: Vec<NodeId> = (0..count).collect();
    for id in (0..count).rev() {
        if let [reader] = readers[id][..] {
            let joins = graph.nodes[id].op.is_simple() && graph.nodes[reader].op.is_simple();
            if joins && !is_output[id] {
                roots[id] = roots[reader];
            }
        }
    }
    let mut groups = vec![Vec::new(); count];
    for (id, node) in graph.nodes.iter().enumerate() {
        if node.op.is_simple() {
            groups[roots[id]].push(id);
        }
    }
    groups
}

fn reads_constant(graph: &Graph, node: &Node) -> bool {
    node.inputs
        .iter()
        .any(|&input| matches!(graph.nodes[input].op, Op::Const(_)))
}

/// The node that computes a whole group.
fn fused(graph: &Graph, group: &[NodeId]) -> Node {
    let mut inputs: Vec<NodeId> = Vec::new();
    let mut operand = |id: NodeId| {
        if let Op::Const(value) = graph.nodes[id].op {
            return Operand::Constant(value);
        }
        if let Ok(step) = group.binary_search(&id) {
            return Operand::Step(step);
        }
        let known = inputs.iter().position(|&input| input == id);
        Operand::Input(known.unwrap_or_else(|| {
            inputs.push(id);
            inputs.len() - 1
        }))
    };
    let steps = group
        .iter()
        .map(|&id| {
            let node = &graph.nodes[id];
            match node.op {
                Op::Unary(operation) => Step::Unary(operation, operand(node.inputs[0])),
                Op::Binary(operation) => {
                    let a = operand(node.inputs[0]);
                    Step::Binary(operation, a, operand(node.inputs[1]))
                }
                _ => unreachable!("a group has only simple nodes"),
            }
        })
        .collect();
    Node {
        op: Op::Fused(steps),
        inputs,
        shape: graph.nodes[group[0]].shape.clone(),
    }
}
