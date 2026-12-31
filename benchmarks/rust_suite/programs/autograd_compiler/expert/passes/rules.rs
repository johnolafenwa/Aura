//! The rules of `fold`, `simplify` and `layout`. Each gets a node with its new
//! inputs, and may give a node that stands for it.

use crate::elements::{Binary, Unary};
use crate::graph::{build_list, Graph, Node, NodeId, Op, Reduction, NONE};
use crate::lists::ListId;

/// Computes operations on constants.
pub fn fold(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    if node.a == NONE {
        return None;
    }
    let a = graph.value(node.a)?;
    let value = match node.op {
        Op::Unary(operation) => operation.apply(a),
        Op::Binary(operation) => operation.apply(a, graph.value(node.b)?),
        Op::Permute(_)
        | Op::Reshape
        | Op::Broadcast(_)
        | Op::Pick { .. }
        | Op::Reduce(Reduction::Max, _) => a,
        Op::Reduce(Reduction::Sum, axes) => a * graph.count(graph.shape_id(node.a), axes) as f32,
        _ => return None,
    };
    Some(graph.constant(value, node.shape))
}

/// The input of a node with this operation.
fn unary_input(graph: &Graph, id: NodeId, operation: Unary) -> Option<NodeId> {
    let node = graph.node(id);
    (node.op == Op::Unary(operation)).then_some(node.a)
}

/// The inputs of a node with this operation.
fn binary_inputs(graph: &Graph, id: NodeId, operation: Binary) -> Option<(NodeId, NodeId)> {
    let node = graph.node(id);
    (node.op == Op::Binary(operation)).then_some((node.a, node.b))
}

/// `z` and the value of `k` if a node is `operation(z, k)` with `k` a constant.
fn with_constant(graph: &Graph, id: NodeId, operation: Binary) -> Option<(NodeId, f32)> {
    let (z, k) = binary_inputs(graph, id, operation)?;
    Some((z, graph.value(k)?))
}

/// Applies rules of arithmetic.
pub fn simplify(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    match node.op {
        Op::Unary(operation) => unary(graph, operation, node.a),
        Op::Binary(operation) => {
            let (a, b) = (node.a, node.b);
            match operation {
                Binary::Add => add(graph, a, b),
                Binary::Sub => sub(graph, a, b),
                Binary::Mul => mul(graph, a, b),
                Binary::Div => div(graph, a, b),
                Binary::Max | Binary::Min => (a == b).then_some(a),
                Binary::Greater | Binary::Equal => None,
            }
        }
        Op::Reduce(Reduction::Sum, axes) => sum(graph, node.a, axes),
        _ => None,
    }
}

fn add(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    let (left, right) = (graph.value(a), graph.value(b));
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
    if graph.value(b) == Some(0.0) {
        return Some(a);
    }
    if graph.value(a) == Some(0.0) {
        return Some(graph.unary(Unary::Neg, b));
    }
    if a == b {
        return Some(graph.constant_like(0.0, a));
    }
    let z = unary_input(graph, b, Unary::Neg)?;
    Some(graph.binary(Binary::Add, a, z))
}

fn mul(graph: &mut Graph, a: NodeId, b: NodeId) -> Option<NodeId> {
    let (left, right) = (graph.value(a), graph.value(b));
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
    let right = graph.value(b);
    if right == Some(1.0) {
        return Some(a);
    }
    if graph.value(a) == Some(0.0) {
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

fn sum(graph: &mut Graph, a: NodeId, axes: ListId) -> Option<NodeId> {
    let node = graph.node(a);
    let Op::Broadcast(keep) = node.op else {
        return None;
    };
    let rank = graph.lists.get(node.shape).len();
    if graph.other_axes(rank, keep) != axes {
        return None;
    }
    let count = graph.count(node.shape, axes);
    let count = graph.constant_like(count as f32, node.a);
    Some(graph.binary(Binary::Mul, node.a, count))
}

/// Joins two lists of axes: `first[i]` for each `i` of `second`.
fn joined(graph: &mut Graph, first: ListId, second: ListId) -> ListId {
    build_list(&mut graph.lists, |lists, new| {
        let first = lists.get(first);
        new.extend(lists.get(second).iter().map(|&i| first[i as usize]));
    })
}

/// Removes and joins operations that only move elements.
pub fn layout(graph: &mut Graph, node: &Node) -> Option<NodeId> {
    let a = node.a;
    if a == NONE {
        return None;
    }
    let before = graph.node(a);
    match node.op {
        Op::Permute(order) => {
            let axes = graph.lists.get(order);
            if axes.is_sorted() {
                return Some(a);
            }
            if let Op::Permute(first) = before.op {
                let order = joined(graph, first, order);
                return Some(graph.permute(before.a, order));
            }
            let sizes = graph.lists.get(before.shape);
            let long_axes = axes.iter().filter(|&&axis| sizes[axis as usize] != 1);
            let is_reshape = long_axes.is_sorted();
            is_reshape.then(|| graph.reshape(a, node.shape))
        }
        Op::Reshape => {
            if before.shape == node.shape {
                return Some(a);
            }
            (before.op == Op::Reshape).then(|| graph.reshape(before.a, node.shape))
        }
        Op::Broadcast(keep) => {
            if before.shape == node.shape {
                return Some(a);
            }
            let Op::Broadcast(first) = before.op else {
                return None;
            };
            let keep = joined(graph, keep, first);
            Some(graph.broadcast(before.a, keep, node.shape))
        }
        Op::Reduce(reduction, axes) => {
            let sizes = graph.lists.get(before.shape);
            let list = graph.lists.get(axes);
            if list.iter().all(|&axis| sizes[axis as usize] == 1) {
                return Some(graph.reshape(a, node.shape));
            }
            let Op::Reduce(first_reduction, first) = before.op else {
                return None;
            };
            if first_reduction != reduction {
                return None;
            }
            let left = graph.other_axes(graph.shape(before.a).len(), first);
            let all = build_list(&mut graph.lists, |lists, new| {
                let left = lists.get(left);
                new.extend_from_slice(lists.get(first));
                new.extend(lists.get(axes).iter().map(|&axis| left[axis as usize]));
                new.sort_unstable();
            });
            Some(graph.reduce(reduction, before.a, all))
        }
        Op::Matmul(left, right) => {
            if let Some(z) = untransposed(graph, a) {
                return Some(graph.add(Op::Matmul(!left, right), z, node.b, node.shape));
            }
            let z = untransposed(graph, node.b)?;
            Some(graph.add(Op::Matmul(left, !right), a, z, node.shape))
        }
        _ => None,
    }
}

/// `z` if a node is a `permute` of `z` that only swaps the last two axes.
fn untransposed(graph: &Graph, id: NodeId) -> Option<NodeId> {
    let node = graph.node(id);
    let Op::Permute(order) = node.op else {
        return None;
    };
    let order = graph.lists.get(order);
    let (front, back) = order.split_at(order.len() - 2);
    let last = order.len() as u32 - 1;
    (front.is_sorted() && back == [last, last - 1]).then_some(node.a)
}
