//! Shares equal nodes and removes those that nothing needs.

use hashbrown::HashTable;

use super::{move_inputs, move_outputs, rebuild};
use crate::graph::{Graph, Node, Op};
use crate::lists::mix;

/// The node with its inputs in order if their order does not matter.
fn sorted(mut node: Node) -> Node {
    if let Op::Binary(operation) = node.op {
        if operation.commutes() && node.a > node.b {
            (node.a, node.b) = (node.b, node.a);
        }
    }
    node
}

fn hash_of(node: &Node) -> u64 {
    // Equal attributes are not needed for equal hashes, so only the common ones count.
    let (kind, detail) = match node.op {
        Op::Const(bits) => (1, bits),
        Op::Input(parameter) => (2, parameter),
        Op::Unary(operation) => (3, operation as u32),
        Op::Binary(operation) => (4, operation as u32),
        Op::Pick { axis, at } => (5, axis ^ at << 4),
        Op::Broadcast(_) => (6, 0),
        Op::Reduce(..) => (7, 0),
        _ => (8, 0),
    };
    let inputs = u64::from(node.a) << 32 | u64::from(node.b);
    let hash = mix(kind << 32 | u64::from(detail), inputs);
    mix(hash, node.shape.number().into()).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// Whether two nodes with sorted inputs compute the same.
fn same(graph: &Graph, a: &Node, b: &Node) -> bool {
    match (a.op, b.op) {
        (Op::Fused(x), Op::Fused(y)) => {
            a.shape == b.shape && graph.fused[x as usize] == graph.fused[y as usize]
        }
        _ => a == b,
    }
}

/// Makes nodes that compute the same thing one node.
pub fn share(graph: &mut Graph) -> usize {
    let mut known: HashTable<u32> = HashTable::with_capacity(graph.nodes.len());
    rebuild(graph, |graph, node| {
        let key = sorted(*node);
        let hash = hash_of(&key);
        let equal = |&id: &u32| same(graph, &sorted(graph.node(id)), &key);
        let first = known.find(hash, equal).copied();
        if first.is_none() {
            let next = graph.nodes.len() as u32;
            known.insert_unique(hash, next, |&id| hash_of(&sorted(graph.node(id))));
        }
        first
    })
}

/// Removes the nodes that no output needs, except inputs.
pub fn remove_dead(graph: &mut Graph) -> usize {
    let count = graph.nodes.len();
    let mut used = vec![false; count];
    for output in &graph.outputs {
        used[output.node as usize] = true;
    }
    for id in (0..count).rev() {
        if used[id] {
            graph.each_input(&graph.nodes[id], |input| used[input as usize] = true);
        }
    }
    let mut places = vec![0; count];
    let mut kept = 0;
    for id in 0..count {
        let mut node = graph.nodes[id];
        if used[id] || matches!(node.op, Op::Input(_)) {
            move_inputs(graph, &mut node, &places);
            graph.nodes[kept] = node;
            places[id] = kept as u32;
            kept += 1;
        }
    }
    graph.nodes.truncate(kept);
    move_outputs(graph, &places);
    count - kept
}
