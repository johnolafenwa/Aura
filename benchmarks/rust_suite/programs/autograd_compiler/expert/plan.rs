//! Gives every node a place in one block of memory.

use crate::graph::{Graph, NodeId, Op};
use crate::text::Text;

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

/// The last use of a place that stays for good.
const NEVER: u32 = u32::MAX;
const IS_INPUT: u32 = u32::MAX - 1;

struct Place {
    offset: usize,
    size: usize,
    /// The last node that uses it, or `NEVER` or `IS_INPUT`.
    last_use: u32,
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

fn last_uses(graph: &Graph) -> Vec<u32> {
    let mut last: Vec<u32> = (0..graph.nodes.len() as u32).collect();
    for (id, node) in (0..).zip(&graph.nodes) {
        graph.each_input(node, |input| last[input as usize] = id);
    }
    for output in &graph.outputs {
        last[output.node as usize] = NEVER;
    }
    for (id, node) in graph.nodes.iter().enumerate().rev() {
        if node.op == Op::Reshape {
            let input = node.a as usize;
            last[input] = last[input].max(last[id]);
        }
    }
    last
}

pub fn plan(graph: &Graph) -> Plan {
    let count = graph.nodes.len();
    let last = last_uses(graph);
    let mut memory = Memory::default();
    let mut places: Vec<Place> = Vec::with_capacity(count);
    // The place of each node.
    let mut place_of: Vec<u32> = Vec::with_capacity(count);
    let mut entries = Vec::with_capacity(count);
    let mut unshared = 0;
    // The inputs are the first nodes.
    for (id, node) in (0..).zip(&graph.nodes) {
        let size = graph.lists.size(node.shape);
        let rounded = size.next_multiple_of(ALIGNMENT);
        unshared += rounded;
        let source = match node.op {
            Op::Reshape => Source::Shares(node.a),
            Op::Unary(_) | Op::Binary(_) | Op::Fused(_) => {
                let mut found = Source::New;
                graph.each_input(node, |input| {
                    let place = &places[place_of[input as usize] as usize];
                    if found == Source::New && place.last_use == id {
                        found = Source::Reuses(input);
                    }
                });
                found
            }
            _ => Source::New,
        };
        let place = match source {
            Source::Shares(input) => place_of[input as usize],
            Source::Reuses(input) => {
                let place = place_of[input as usize];
                places[place as usize].last_use = last[id as usize];
                place
            }
            Source::New => {
                let is_input = matches!(node.op, Op::Input(_));
                places.push(Place {
                    offset: memory.take(rounded),
                    size: rounded,
                    last_use: if is_input {
                        IS_INPUT
                    } else {
                        last[id as usize]
                    },
                });
                places.len() as u32 - 1
            }
        };
        place_of.push(place);
        entries.push(Entry {
            operation: node.op.name(),
            source,
            offset: places[place as usize].offset,
            size,
        });
        // Only the places of this node and its inputs can end here.
        let mut end = |used: NodeId| {
            let place = &mut places[place_of[used as usize] as usize];
            if place.last_use == id {
                memory.release(place.offset, place.size);
                place.last_use = NEVER;
            }
        };
        graph.each_input(node, &mut end);
        end(id);
    }
    Plan {
        arena: memory.end,
        unshared,
        entries,
    }
}

impl Plan {
    pub fn write(&self, text: &mut Text) {
        text.word("plan arena=");
        text.number(self.arena);
        text.word(" unshared=");
        text.number(self.unshared);
        text.word("\n");
        for (id, entry) in self.entries.iter().enumerate() {
            text.word("%");
            text.number(id);
            text.word(" ");
            text.word(entry.operation);
            match entry.source {
                Source::New => {
                    text.word(" at ");
                    text.number(entry.offset);
                    text.word(" size ");
                    text.number(entry.size);
                }
                Source::Shares(input) => {
                    text.word(" shares %");
                    text.number(input as usize);
                }
                Source::Reuses(input) => {
                    text.word(" reuses %");
                    text.number(input as usize);
                }
            }
            text.word("\n");
        }
    }
}
