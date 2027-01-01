//! Applies rules of arithmetic.

use crate::elements::{Binary, Unary};
use crate::graph::{other_axes, Graph, Node, NodeId, Op, Reduction};

/// The value of a constant node.
fn constant(graph: &Graph, id: NodeId) -> Option<f32> {
    match graph.nodes[id].op {
        Op::Const(value) => Some(value),
        _ => None,
    }
}

/// The input of a node with this operation.
fn unary_input(graph: &Graph, id: NodeId, operation: Unary) -> Option<NodeId> {
    let node = &graph.nodes[id];
    (node.op == Op::Unary(operation)).then(|| node.inputs[0])
}

/// The inputs of a node with this operation.
fn binary_inputs(graph: &Graph, id: NodeId, operation: Binary) -> Option<(NodeId, NodeId)> {
    let node = &graph.nodes[id];
    (node.op == Op::Binary(operation)).then(|| (node.inputs[0], node.inputs[1]))
}

/// `z` and the value of `k` if a node is `operation(z, k)` with `k` a constant.
fn with_constant(graph: &Graph, id: NodeId, operation: Binary) -> Option<(NodeId, f32)> {
    let (z, k) = binary_inputs(graph, id, operation)?;
    Some((z, constant(graph, k)?))
}

pub fn rule(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    match &node.op {
        Op::Unary(operation) => unary(graph, *operation, node.inputs[0]),
        Op::Binary(operation) => {
            let (a, b) = (node.inputs[0], node.inputs[1]);
            match operation {
                Binary::Add => add(graph, a, b),
                Binary::Sub => sub(graph, a, b),
                Binary::Mul => mul(graph, a, b),
                Binary::Div => div(graph, a, b),
                Binary::Max | Binary::Min => (a == b).then_some(a),
                Binary::Greater | Binary::Equal => None,
            }
        }
        Op::Reduce(Reduction::Sum, axes) => sum(graph, node.inputs[0], axes),
        _ => None,
    }
}

fn add(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    let (left, right) = (constant(graph, a), constant(graph, b));
    if right == Some(0.0) {
        return Some(a);
    }
    if left == Some(0.0) {
        return Some(b);
    }
    if left.is_some() && right.is_none() {
        return Some(graph.binary(Binary::Add, b, a));
    }
    if a == b {
        let two = graph.constant_like(2.0, a);
        return Some(graph.binary(Binary::Mul, a, two));
    }
    if let Some(z) = unary_input(graph, b, Unary::Neg) {
        return Some(graph.binary(Binary::Sub, a, z));
    }
    if let Some(z) = unary_input(graph, a, Unary::Neg) {
        return Some(graph.binary(Binary::Sub, b, z));
    }
    let value = right?;
    let (z, k) = with_constant(graph, a, Binary::Add)?;
    let sum = graph.constant_like(k + value, a);
    Some(graph.binary(Binary::Add, z, sum))
}

fn sub(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    if constant(graph, b) == Some(0.0) {
        return Some(a);
    }
    if constant(graph, a) == Some(0.0) {
        return Some(graph.unary(Unary::Neg, b));
    }
    if a == b {
        return Some(graph.constant_like(0.0, a));
    }
    let z = unary_input(graph, b, Unary::Neg)?;
    Some(graph.binary(Binary::Add, a, z))
}

fn mul(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    let (left, right) = (constant(graph, a), constant(graph, b));
    if right == Some(1.0) {
        return Some(a);
    }
    if left == Some(1.0) {
        return Some(b);
    }
    if left == Some(0.0) || right == Some(0.0) {
        return Some(graph.constant_like(0.0, a));
    }
    if left.is_some() && right.is_none() {
        return Some(graph.binary(Binary::Mul, b, a));
    }
    if right == Some(-1.0) {
        return Some(graph.unary(Unary::Neg, a));
    }
    let negated = |x| unary_input(graph, x, Unary::Neg);
    if let (Some(u), Some(v)) = (negated(a), negated(b)) {
        return Some(graph.binary(Binary::Mul, u, v));
    }
    let value = right?;
    let (z, k) = with_constant(graph, a, Binary::Mul)?;
    let product = graph.constant_like(k * value, a);
    Some(graph.binary(Binary::Mul, z, product))
}

fn div(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    let right = constant(graph, b);
    if right == Some(1.0) {
        return Some(a);
    }
    if constant(graph, a) == Some(0.0) {
        return Some(graph.constant_like(0.0, a));
    }
    let inverse = 1.0 / right.filter(|&value| value != 0.0)?;
    if !inverse.is_finite() {
        return None;
    }
    let inverse = graph.constant_like(inverse, a);
    Some(graph.binary(Binary::Mul, a, inverse))
}

fn unary(graph: &mut Graph, operation: Unary, a: NodeId) -> Option<NodeId> {
    match operation {
        Unary::Neg => {
            if let Some(z) = unary_input(graph, a, Unary::Neg) {
                return Some(z);
            }
            let (u, v) = binary_inputs(graph, a, Binary::Sub)?;
            Some(graph.binary(Binary::Sub, v, u))
        }
        Unary::Log => unary_input(graph, a, Unary::Exp),
        Unary::Relu => unary_input(graph, a, Unary::Relu).map(|_| a),
        Unary::Abs => {
            if unary_input(graph, a, Unary::Abs).is_some() {
                return Some(a);
            }
            let z = unary_input(graph, a, Unary::Neg)?;
            Some(graph.unary(Unary::Abs, z))
        }
        Unary::Exp | Unary::Sqrt | Unary::Tanh => None,
    }
}

fn sum(graph: &mut Graph, a: NodeId, axes: &[usize]) -> Option<NodeId> {
    let node = &graph.nodes[a];
    let Op::Broadcast(keep) = &node.op else {
        return None;
    };
    if other_axes(node.shape.len(), keep) != axes {
        return None;
    }
    let count: usize = axes.iter().map(|&axis| node.shape[axis]).product();
    let z = node.inputs[0];
    let count = graph.constant_like(count as f32, z);
    Some(graph.binary(Binary::Mul, z, count))
}
