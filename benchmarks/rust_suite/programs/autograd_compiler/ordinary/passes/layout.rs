//! Removes and joins operations that only move elements.

use crate::graph::{other_axes, Graph, Node, NodeId, Op};

pub fn rule(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    let a = *node.inputs.first()?;
    let before = &graph.nodes[a];
    match &node.op {
        Op::Permute(order) => {
            if order.is_sorted() {
                return Some(a);
            }
            if let Op::Permute(first) = &before.op {
                let joined = order.iter().map(|&axis| first[axis]).collect();
                return Some(graph.permute(before.inputs[0], joined));
            }
            let long_axes = order.iter().filter(|&&axis| before.shape[axis] != 1);
            long_axes
                .is_sorted()
                .then(|| graph.reshape(a, node.shape.clone()))
        }
        Op::Reshape => {
            if before.shape == node.shape {
                return Some(a);
            }
            let z = (before.op == Op::Reshape).then(|| before.inputs[0])?;
            Some(graph.reshape(z, node.shape.clone()))
        }
        Op::Broadcast(keep) => {
            if before.shape == node.shape {
                return Some(a);
            }
            let Op::Broadcast(first) = &before.op else {
                return None;
            };
            let joined = first.iter().map(|&axis| keep[axis]).collect();
            Some(graph.broadcast(before.inputs[0], joined, node.shape.clone()))
        }
        Op::Reduce(reduction, axes) => {
            if axes.iter().all(|&axis| before.shape[axis] == 1) {
                return Some(graph.reshape(a, node.shape.clone()));
            }
            let Op::Reduce(first_reduction, first) = &before.op else {
                return None;
            };
            if first_reduction != reduction {
                return None;
            }
            let z = before.inputs[0];
            let left = other_axes(graph.shape(z).len(), first);
            let mut joined = first.clone();
            joined.extend(axes.iter().map(|&axis| left[axis]));
            joined.sort_unstable();
            Some(graph.reduce(*reduction, z, joined))
        }
        Op::Matmul(left, right) => {
            let b = node.inputs[1];
            let (op, inputs) = if let Some(z) = untransposed(graph, a) {
                (Op::Matmul(!left, *right), vec![z, b])
            } else {
                let z = untransposed(graph, b)?;
                (Op::Matmul(*left, !right), vec![a, z])
            };
            Some(graph.add(op, inputs, node.shape.clone()))
        }
        _ => None,
    }
}

/// `z` if a node is a `permute` of `z` that only swaps the last two axes.
fn untransposed(graph: &Graph, id: NodeId) -> Option<NodeId> {
    let node = &graph.nodes[id];
    let Op::Permute(order) = &node.op else {
        return None;
    };
    let mut order = order.clone();
    let rank = order.len();
    order.swap(rank - 2, rank - 1);
    order.is_sorted().then(|| node.inputs[0])
}
