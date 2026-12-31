//! Adds the gradient of a graph's output to the graph.

use crate::elements::{Binary, Unary};
use crate::graph::{build_list, Graph, NodeId, Op, Output, Reduction, NONE};
use crate::lists::ListId;
use crate::lower::inverse;

/// Extends the graph with the gradient of its first output for these
/// parameters, whose numbers are also those of their nodes.
pub fn differentiate(graph: &mut Graph, targets: &[u32]) {
    let count = graph.nodes.len();
    let value = graph.outputs[0].node;
    let mut needed = vec![false; count];
    for &target in targets {
        needed[target as usize] = true;
    }
    for id in graph.parameters.len()..count {
        let node = graph.nodes[id];
        needed[id] = match node.op {
            Op::Index | Op::Binary(Binary::Greater | Binary::Equal) => false,
            Op::Gather => needed[node.a as usize],
            _ => {
                node.a != NONE
                    && (needed[node.a as usize] || node.b != NONE && needed[node.b as usize])
            }
        };
    }

    let mut gradients = vec![NONE; count];
    if needed[value as usize] {
        gradients[value as usize] = graph.constant_like(1.0, value);
    }
    for id in (0..count).rev() {
        let gradient = gradients[id];
        if gradient == NONE || !needed[id] {
            continue;
        }
        let node = graph.nodes[id];
        for (side, input) in [node.a, node.b].into_iter().enumerate() {
            if input == NONE || !needed[input as usize] {
                continue;
            }
            let new = contribution(graph, id as NodeId, side, gradient);
            let old = gradients[input as usize];
            gradients[input as usize] = if old == NONE {
                new
            } else {
                graph.binary(Binary::Add, old, new)
            };
        }
    }
    for &target in targets {
        let mut node = gradients[target as usize];
        if node == NONE {
            node = graph.constant_like(0.0, target);
        }
        graph.outputs.push(Output {
            gradient_of: Some(target),
            node,
        });
    }
}

/// Swaps the last two axes.
fn transposed(graph: &mut Graph, x: NodeId) -> NodeId {
    let rank = graph.shape(x).len();
    let order = build_list(&mut graph.lists, |_, new| {
        new.extend(0..rank as u32);
        new.swap(rank - 2, rank - 1);
    });
    graph.permute(x, order)
}

/// `x` repeated along `axes`, which are missing from it, in the shape of `like`.
fn restored(graph: &mut Graph, x: NodeId, axes: ListId, like: NodeId) -> NodeId {
    let shape = graph.shape_id(like);
    let keep = graph.other_axes(graph.lists.get(shape).len(), axes);
    graph.broadcast(x, keep, shape)
}

/// What the node `y` with gradient `g` adds to the gradient of its input `side`.
fn contribution(graph: &mut Graph, y: NodeId, side: usize, g: NodeId) -> NodeId {
    let node = graph.node(y);
    let x = [node.a, node.b][side];
    let shape = graph.shape_id(x);
    match node.op {
        Op::Unary(operation) => unary_contribution(graph, operation, x, y, g),
        Op::Binary(operation) => {
            binary_contribution(graph, operation, [node.a, node.b], side, y, g)
        }
        Op::Reduce(Reduction::Sum, axes) => restored(graph, g, axes, x),
        Op::Reduce(Reduction::Max, axes) => {
            let wide = restored(graph, g, axes, x);
            let largest = restored(graph, y, axes, x);
            let chosen = graph.binary(Binary::Equal, x, largest);
            graph.binary(Binary::Mul, wide, chosen)
        }
        Op::Permute(order) => {
            let back = inverse(graph, order);
            graph.permute(g, back)
        }
        Op::Reshape => graph.reshape(g, shape),
        Op::Broadcast(keep) => {
            let axes = graph.other_axes(graph.shape(y).len(), keep);
            graph.reduce(Reduction::Sum, g, axes)
        }
        Op::Pick { axis, at } => graph.add(Op::Place { axis, at }, g, NONE, shape),
        Op::Matmul(..) => {
            let (a, b) = if side == 0 {
                (g, transposed(graph, node.b))
            } else {
                (transposed(graph, node.a), g)
            };
            graph.add(Op::Matmul(false, false), a, b, shape)
        }
        Op::Gather => graph.add(Op::Scatter, node.b, g, shape),
        Op::Softmax { log } => {
            let last = graph.shape(y).len() as u32 - 1;
            let last = graph.lists.id(&[last]);
            if log {
                let chances = graph.unary(Unary::Exp, y);
                let sum = graph.reduce(Reduction::Sum, g, last);
                let sum = restored(graph, sum, last, y);
                let part = graph.binary(Binary::Mul, chances, sum);
                graph.binary(Binary::Sub, g, part)
            } else {
                let product = graph.binary(Binary::Mul, g, y);
                let sum = graph.reduce(Reduction::Sum, product, last);
                let sum = restored(graph, sum, last, y);
                let rest = graph.binary(Binary::Sub, g, sum);
                graph.binary(Binary::Mul, y, rest)
            }
        }
        Op::Conv(window) => {
            if side == 0 {
                graph.add(Op::ConvImages(window), g, node.b, shape)
            } else {
                graph.add(Op::ConvFilters(window), node.a, g, shape)
            }
        }
        op => unreachable!("a lowered graph has no gradient through `{}`", op.name()),
    }
}

fn unary_contribution(
    graph: &mut Graph,
    operation: Unary,
    x: NodeId,
    y: NodeId,
    g: NodeId,
) -> NodeId {
    match operation {
        Unary::Neg => graph.unary(Unary::Neg, g),
        Unary::Exp => graph.binary(Binary::Mul, g, y),
        Unary::Log => graph.binary(Binary::Div, g, x),
        Unary::Sqrt => {
            let slope = graph.binary(Binary::Div, g, y);
            let half = graph.constant_like(0.5, y);
            graph.binary(Binary::Mul, slope, half)
        }
        Unary::Tanh => {
            let one = graph.constant_like(1.0, y);
            let square = graph.binary(Binary::Mul, y, y);
            let slope = graph.binary(Binary::Sub, one, square);
            graph.binary(Binary::Mul, g, slope)
        }
        Unary::Relu => {
            let zero = graph.constant_like(0.0, x);
            let slope = graph.binary(Binary::Greater, x, zero);
            graph.binary(Binary::Mul, g, slope)
        }
        Unary::Abs => {
            let zero = graph.constant_like(0.0, x);
            let above = graph.binary(Binary::Greater, x, zero);
            let zero = graph.constant_like(0.0, x);
            let below = graph.binary(Binary::Greater, zero, x);
            let sign = graph.binary(Binary::Sub, above, below);
            graph.binary(Binary::Mul, g, sign)
        }
    }
}

fn binary_contribution(
    graph: &mut Graph,
    operation: Binary,
    [a, b]: [NodeId; 2],
    side: usize,
    y: NodeId,
    g: NodeId,
) -> NodeId {
    match (operation, side) {
        (Binary::Add, _) | (Binary::Sub, 0) => g,
        (Binary::Sub, _) => graph.unary(Unary::Neg, g),
        (Binary::Mul, 0) => graph.binary(Binary::Mul, g, b),
        (Binary::Mul, _) => graph.binary(Binary::Mul, g, a),
        (Binary::Div, 0) => graph.binary(Binary::Div, g, b),
        (Binary::Div, _) => {
            let product = graph.binary(Binary::Mul, g, y);
            let slope = graph.binary(Binary::Div, product, b);
            graph.unary(Unary::Neg, slope)
        }
        (Binary::Max | Binary::Min, _) => {
            let (more, less) = if operation == Binary::Max {
                (a, b)
            } else {
                (b, a)
            };
            if side == 0 {
                let chosen = graph.binary(Binary::Greater, more, less);
                return graph.binary(Binary::Mul, g, chosen);
            }
            let one = graph.constant_like(1.0, y);
            let chosen = graph.binary(Binary::Greater, more, less);
            let other = graph.binary(Binary::Sub, one, chosen);
            graph.binary(Binary::Mul, g, other)
        }
        (Binary::Greater | Binary::Equal, _) => unreachable!("it needs no gradient"),
    }
}
