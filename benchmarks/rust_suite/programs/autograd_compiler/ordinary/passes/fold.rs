//! Computes operations on constants.

use crate::graph::{Graph, Node, NodeId, Op, Reduction};

pub fn rule(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    let values = node
        .inputs
        .iter()
        .map(|&input| match graph.nodes[input].op {
            Op::Const(value) => Some(value),
            _ => None,
        })
        .collect::<Option<Vec<f32>>>()?;
    let value = match (&node.op, &values[..]) {
        (Op::Unary(operation), &[x]) => operation.apply(x),
        (Op::Binary(operation), &[a, b]) => operation.apply(a, b),
        (
            Op::Permute(_)
            | Op::Reshape
            | Op::Broadcast(_)
            | Op::Pick { .. }
            | Op::Reduce(Reduction::Max, _),
            &[x],
        ) => x,
        (Op::Reduce(Reduction::Sum, axes), &[x]) => {
            let shape = graph.shape(node.inputs[0]);
            x * axes.iter().map(|&axis| shape[axis]).product::<usize>() as f32
        }
        _ => return None,
    };
    Some(graph.constant(value, node.shape.clone()))
}
