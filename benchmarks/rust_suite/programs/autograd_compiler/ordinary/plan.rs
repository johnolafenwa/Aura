//! Gives every node a place in one block of memory.

use std::fmt::{self, Display, Formatter};
use std::ops::Range;

use crate::graph::{Graph, Node, NodeId, Op};

const ALIGNMENT: usize = 16;

/// How a node got its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    New,
    Shares(NodeId),
    Reuses(NodeId),
}

#[derive(Clone, Debug)]
pub struct Entry {
    operation: &'static str,
    source: Source,
    pub offset: usize,
    /// The number of elements.
    pub size: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The size of the block.
    pub arena: usize,
    /// The size that all nodes need without sharing.
    pub unshared: usize,
    pub entries: Vec<Entry>,
}

impl Entry {
    pub fn range(&self) -> Range<usize> {
        self.offset..self.offset + self.size
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LastUse {
    At(NodeId),
    Never,
}

struct Place {
    offset: usize,
    size: usize,
    last_use: LastUse,
    is_input: bool,
}

#[derive(Clone, Copy)]
struct Block {
    offset: usize,
    size: usize,
}

/// The free blocks in the order of their offsets, and the end of the arena.
#[derive(Default)]
struct Memory {
    free: Vec<Block>,
    end: usize,
}

impl Memory {
    fn take(&mut self, size: usize) -> usize {
        let fitting = (0..self.free.len())
            .filter(|&i| self.free[i].size >= size)
            .min_by_key(|&i| self.free[i].size);
        if let Some(i) = fitting {
            let block = &mut self.free[i];
            let offset = block.offset;
            block.offset += size;
            block.size -= size;
            if block.size == 0 {
                self.free.remove(i);
            }
            return offset;
        }
        let end = self.end;
        let offset = self
            .free
            .pop_if(|last| last.offset + last.size == end)
            .map_or(end, |last| last.offset);
        self.end = offset + size;
        offset
    }

    fn release(&mut self, offset: usize, size: usize) {
        let mut i = self.free.partition_point(|block| block.offset < offset);
        self.free.insert(i, Block { offset, size });
        if i > 0 && self.free[i - 1].offset + self.free[i - 1].size == offset {
            self.free[i - 1].size += size;
            self.free.remove(i);
            i -= 1;
        }
        if let Some(&next) = self.free.get(i + 1) {
            if self.free[i].offset + self.free[i].size == next.offset {
                self.free[i].size += next.size;
                self.free.remove(i + 1);
            }
        }
    }
}

fn last_uses(graph: &Graph) -> Vec<LastUse> {
    let mut last: Vec<LastUse> = (0..graph.nodes.len()).map(LastUse::At).collect();
    for (id, node) in graph.nodes.iter().enumerate() {
        for &input in &node.inputs {
            last[input] = last[input].max(LastUse::At(id));
        }
    }
    for output in &graph.outputs {
        last[output.node] = LastUse::Never;
    }
    for (id, node) in graph.nodes.iter().enumerate().rev() {
        if node.op == Op::Reshape {
            let input = node.inputs[0];
            last[input] = last[input].max(last[id]);
        }
    }
    last
}

fn rounded(node: &Node) -> usize {
    node.size().next_multiple_of(ALIGNMENT)
}

pub fn plan(graph: &Graph) -> Plan {
    let last = last_uses(graph);
    let mut memory = Memory::default();
    let mut places: Vec<Place> = Vec::new();
    // The place of each node.
    let mut place_of = vec![0; graph.nodes.len()];
    for (id, _) in graph.inputs() {
        let size = rounded(&graph.nodes[id]);
        place_of[id] = places.len();
        places.push(Place {
            offset: memory.end,
            size,
            last_use: LastUse::Never,
            is_input: true,
        });
        memory.end += size;
    }

    let mut entries = Vec::with_capacity(graph.nodes.len());
    for (id, node) in graph.nodes.iter().enumerate() {
        let now = LastUse::At(id);
        let source = match node.op {
            Op::Input(_) => Source::New,
            Op::Reshape => Source::Shares(node.inputs[0]),
            Op::Unary(_) | Op::Binary(_) | Op::Fused(_) => node
                .inputs
                .iter()
                .find(|&&input| {
                    let place = &places[place_of[input]];
                    !place.is_input && place.last_use == now
                })
                .map_or(Source::New, |&input| Source::Reuses(input)),
            _ => Source::New,
        };
        match source {
            Source::Shares(input) => place_of[id] = place_of[input],
            Source::Reuses(input) => {
                place_of[id] = place_of[input];
                places[place_of[id]].last_use = last[id];
            }
            Source::New if matches!(node.op, Op::Input(_)) => {}
            Source::New => {
                let size = rounded(node);
                place_of[id] = places.len();
                places.push(Place {
                    offset: memory.take(size),
                    size,
                    last_use: last[id],
                    is_input: false,
                });
            }
        }
        // Only the places of this node and its inputs can end here.
        for &used in node.inputs.iter().chain([&id]) {
            let place = &mut places[place_of[used]];
            if place.last_use == now && !place.is_input {
                memory.release(place.offset, place.size);
                place.last_use = LastUse::Never;
            }
        }
        entries.push(Entry {
            operation: node.op.name(),
            source,
            offset: places[place_of[id]].offset,
            size: node.size(),
        });
    }
    Plan {
        arena: memory.end,
        unshared: graph.nodes.iter().map(rounded).sum(),
        entries,
    }
}

impl Display for Plan {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        writeln!(f, "plan arena={} unshared={}", self.arena, self.unshared)?;
        for (id, entry) in self.entries.iter().enumerate() {
            write!(f, "%{id} {} ", entry.operation)?;
            match entry.source {
                Source::New => writeln!(f, "at {} size {}", entry.offset, entry.size)?,
                Source::Shares(input) => writeln!(f, "shares %{input}")?,
                Source::Reuses(input) => writeln!(f, "reuses %{input}")?,
            }
        }
        Ok(())
    }
}
