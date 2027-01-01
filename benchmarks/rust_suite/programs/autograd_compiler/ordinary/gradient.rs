//! Adds the gradient of a graph's output to the graph.

use crate::elements::{Binary, Unary};
use crate::graph::{other_axes, Graph, NodeId, Op, Output, Reduction};
use crate::lower::inverse;

/// Extends the graph with the gradient of its first output for the inputs `names`.
pub fn differentiate(graph: &mut Graph, names: &[String]) {
    let count = graph.nodes.len();
    let targets: Vec<NodeId> = names
        .iter()
        .map(|name| {
            let found = graph.inputs().find(|(_, input)| input == name);
            found.expect("the caller checked the names").0
        })
        .collect();
    let value = graph.outputs[0].node;

    let mut needed = vec![false; count];
    for id in 0..count {
        let node = &graph.nodes[id];
        needed[id] = match &node.op {
            Op::Index | Op::Binary(Binary::Greater | Binary::Equal) => false,
            Op::Gather => needed[node.inputs[0]],
            _ => targets.contains(&id) || node.inputs.iter().any(|&input| needed[input]),
        };
    }

    let mut gradients: Vec<Option<NodeId>> = vec![None; count];
    if needed[value] {
        gradients[value] = Some(graph.constant(1.0, vec![]));
    }
    for id in (0..count).rev() {
        let Some(gradient) = gradients[id].filter(|_| needed[id]) else {
            continue;
        };
        for side in 0..graph.nodes[id].inputs.len() {
            let input = graph.nodes[id].inputs[side];
            if !needed[input] {
                continue;
            }
            let new = contribution(graph, id, side, gradient);
            gradients[input] = Some(match gradients[input] {
                Some(old) => graph.binary(Binary::Add, old, new),
                None => new,
            });
        }
    }
    for (name, target) in names.iter().zip(targets) {
        let node = gradients[target].unwrap_or_else(|| graph.constant_like(0.0, target));
        graph.outputs.push(Output {
            label: format!("grad {name}"),
            node,
        });
    }
}

/// Swaps the last two axes.
fn transposed(graph: &mut Graph, x: NodeId) -> NodeId {
    let rank = graph.shape(x).len();
    let mut order: Vec<usize> = (0..rank).collect();
    order.swap(rank - 2, rank - 1);
    graph.permute(x, order)
}

/// `x` repeated along `axes`, which are missing from it, in the shape of `like`.
fn restored(graph: &mut Graph, x: NodeId, axes: &[usize], like: NodeId) -> NodeId {
    let shape = graph.shape(like).clone();
    graph.broadcast(x, other_axes(shape.len(), axes), shape)
}

/// What the node `y` with gradient `g` adds to the gradient of its input `side`.
fn contribution(graph: &mut Graph, y: NodeId, side: usize, g: NodeId) -> NodeId {
    let node = graph.nodes[y].clone();
    let x = node.inputs[side];
    match node.op {
        Op::Unary(operation) => unary_contribution(graph, operation, x, y, g),
        Op::Binary(operation) => {
            let (a, b) = (node.inputs[0], node.inputs[1]);
            binary_contribution(graph, operation, [a, b], side, y, g)
        }
        Op::Reduce(Reduction::Sum, axes) => restored(graph, g, &axes, x),
        Op::Reduce(Reduction::Max, axes) => {
            let wide = restored(graph, g, &axes, x);
            let largest = restored(graph, y, &axes, x);
            let chosen = graph.binary(Binary::Equal, x, largest);
            graph.binary(Binary::Mul, wide, chosen)
        }
        Op::Permute(order) => graph.permute(g, inverse(&order)),
        Op::Reshape => graph.reshape(g, graph.shape(x).clone()),
        Op::Broadcast(keep) => {
            let axes = other_axes(node.shape.len(), &keep);
            graph.reduce(Reduction::Sum, g, axes)
        }
        Op::Pick { axis, at } => {
            let shape = graph.shape(x).clone();
            graph.add(Op::Place { axis, at }, vec![g], shape)
        }
        Op::Matmul(..) => {
            let shape = graph.shape(x).clone();
            let inputs = if side == 0 {
                vec![g, transposed(graph, node.inputs[1])]
            } else {
                vec![transposed(graph, node.inputs[0]), g]
            };
            graph.add(Op::Matmul(false, false), inputs, shape)
        }
        Op::Gather => {
            let shape = graph.shape(x).clone();
            graph.add(Op::Scatter, vec![node.inputs[1], g], shape)
        }
        Op::Softmax { log } => {
            let last = [node.shape.len() - 1];
            if log {
                let chances = graph.unary(Unary::Exp, y);
                let sum = graph.reduce(Reduction::Sum, g, last.to_vec());
                let sum = restored(graph, sum, &last, y);
                let part = graph.binary(Binary::Mul, chances, sum);
                graph.binary(Binary::Sub, g, part)
            } else {
                let product = graph.binary(Binary::Mul, g, y);
                let sum = graph.reduce(Reduction::Sum, product, last.to_vec());
                let sum = restored(graph, sum, &last, y);
                let rest = graph.binary(Binary::Sub, g, sum);
                graph.binary(Binary::Mul, y, rest)
            }
        }
        Op::Conv(window) => {
            let shape = graph.shape(x).clone();
            let (images, filters) = (node.inputs[0], node.inputs[1]);
            if side == 0 {
                graph.add(Op::ConvImages(window), vec![g, filters], shape)
            } else {
                graph.add(Op::ConvFilters(window), vec![images, g], shape)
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
