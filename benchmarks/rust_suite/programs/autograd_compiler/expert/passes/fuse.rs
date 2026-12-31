//! Joins operations on each element into small programs.

use super::{move_inputs, move_outputs};
use crate::graph::{Fused, Graph, NodeId, Op, Operand, Step, NONE};

/// The reader of a node that has none, and of one that has several.
const NOBODY: NodeId = NONE;
const SEVERAL: NodeId = NONE - 1;

pub fn fuse(graph: &mut Graph) -> usize {
    let count = graph.nodes.len();
    let roots = roots(graph);
    // The next member of each node's group, and the first of each root's.
    let mut next = vec![NONE; count];
    let mut first = vec![NONE; count];
    for id in (0..count).rev() {
        let root = roots[id] as usize;
        next[id] = first[root];
        first[root] = id as NodeId;
    }
    let old = std::mem::replace(&mut graph.nodes, Vec::with_capacity(count));
    let value = |id: NodeId| match old[id as usize].op {
        Op::Const(bits) => Some(bits),
        _ => None,
    };
    let mut places = vec![0; count];
    let mut members: Vec<NodeId> = Vec::new();
    let mut changed = 0;
    for (id, mut node) in old.iter().copied().enumerate() {
        if roots[id] as usize != id {
            continue;
        }
        let reads_constant =
            || value(node.a).is_some() || node.b != NONE && value(node.b).is_some();
        if node.op.is_simple() && (first[id] as usize != id || reads_constant()) {
            members.clear();
            let mut member = first[id];
            while member != NONE {
                members.push(member);
                member = next[member as usize];
            }
            let mut inputs: Vec<NodeId> = Vec::new();
            let mut operand = |id: NodeId| {
                if let Some(bits) = value(id) {
                    return Operand::Constant(bits);
                }
                if let Ok(step) = members.binary_search(&id) {
                    return Operand::Step(step as u32);
                }
                let known = inputs.iter().position(|&input| input == id);
                Operand::Input(known.unwrap_or_else(|| {
                    inputs.push(id);
                    inputs.len() - 1
                }) as u32)
            };
            let steps = members
                .iter()
                .map(|&id| {
                    let node = old[id as usize];
                    match node.op {
                        Op::Unary(operation) => Step::Unary(operation, operand(node.a)),
                        Op::Binary(operation) => {
                            let a = operand(node.a);
                            Step::Binary(operation, a, operand(node.b))
                        }
                        _ => unreachable!("a group has only simple nodes"),
                    }
                })
                .collect();
            node.op = Op::Fused(graph.fused.len() as u32);
            node.a = NONE;
            node.b = NONE;
            graph.fused.push(Fused { steps, inputs });
            changed += 1;
        }
        move_inputs(graph, &mut node, &places);
        places[id] = graph.push(node);
    }
    move_outputs(graph, &places);
    changed
}

/// The last node of the group of each node.
fn roots(graph: &Graph) -> Vec<NodeId> {
    let count = graph.nodes.len();
    let mut readers = vec![NOBODY; count];
    for (id, node) in (0..).zip(&graph.nodes) {
        graph.each_input(node, |input| {
            let reader = &mut readers[input as usize];
            if *reader != id {
                *reader = if *reader == NOBODY { id } else { SEVERAL };
            }
        });
    }
    for output in &graph.outputs {
        readers[output.node as usize] = SEVERAL;
    }
    let mut roots: Vec<NodeId> = (0..count as NodeId).collect();
    for id in (0..count).rev() {
        let reader = readers[id];
        if reader < SEVERAL && graph.nodes[id].op.is_simple() && graph.node(reader).op.is_simple() {
            roots[id] = roots[reader as usize];
        }
    }
    roots
}
