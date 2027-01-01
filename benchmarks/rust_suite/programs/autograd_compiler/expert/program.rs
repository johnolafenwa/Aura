//! Turns a planned graph into instructions for the loops of `simd`.

use crate::elements::{Binary, Unary};
use crate::graph::{self, Graph, Node, NodeId, Op, Reduction, Step, Window, NONE};
use crate::simd::{Element, Lanes, Loop, MicroStep, Operand, Sizes, BLOCK, LANES};

/// The elements of a block of a fused program.
const BLOCK_SIZE: usize = BLOCK * LANES;

/// About how many places of a filter to do at a time.
const MOST_PLACES: usize = 1024;

#[derive(Clone, Copy, Debug)]
pub enum Which {
    Copy,
    Sum,
    Largest,
}

/// Which of the three tensors of a convolution is computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Result,
    Images,
    Filters,
}

/// A convolution or one of its gradients. All of them multiply matrices whose
/// one side has a column for each place of the filter in an image.
#[derive(Clone, Copy, Debug)]
pub struct Convolution {
    pub part: Part,
    pub images: usize,
    pub filters: usize,
    pub result: usize,
    /// Images, channels, rows, columns.
    pub image_sizes: [usize; 4],
    pub filter_sizes: [usize; 4],
    pub result_sizes: [usize; 4],
    pub window: Window,
    /// How many rows of each result to do at a time.
    pub chunk: usize,
}

/// One instruction. Offsets count elements of the memory.
#[derive(Clone, Copy, Debug)]
pub enum Instruction {
    /// Runs steps from `Program::steps` on this many lanes.
    Steps {
        first: u32,
        count: u32,
        lanes: u32,
    },
    Fill {
        to: usize,
        lanes: usize,
        value: f32,
    },
    Index {
        to: usize,
        count: usize,
    },
    /// Goes over loops from `Program::loops`.
    Move {
        which: Which,
        first: u32,
        count: u32,
        from: usize,
        to: usize,
    },
    Multiply {
        batches: usize,
        sizes: Sizes,
        flipped: [bool; 2],
        a: usize,
        b: usize,
        to: usize,
    },
    Gather {
        table: usize,
        rows: usize,
        width: usize,
        positions: usize,
        count: usize,
        to: usize,
    },
    Scatter {
        positions: usize,
        count: usize,
        values: usize,
        rows: usize,
        width: usize,
        to: usize,
    },
    Softmax {
        from: usize,
        to: usize,
        rows: usize,
        width: usize,
        log: bool,
    },
    /// A convolution from `Program::convolutions`.
    Convolve(u32),
}

/// Instructions and the memory that they need.
#[derive(Default)]
pub struct Program {
    pub code: Vec<Instruction>,
    /// The instructions before this one do not depend on inputs.
    pub fixed: usize,
    pub steps: Vec<MicroStep>,
    pub loops: Vec<Loop>,
    pub convolutions: Vec<Convolution>,
    /// Where each node is.
    pub offsets: Vec<u32>,
    pub memory: Vec<Aligned>,
    /// Where the memory for packed matrices starts, and that for images.
    pub panel: usize,
    pub image: usize,
}

#[repr(align(64))]
#[derive(Clone, Copy)]
pub struct Aligned(#[allow(dead_code, reason = "it is used through pointers")] pub Lanes);

/// How a graph is laid out in memory and what of it is computed.
pub struct Layout {
    pub offsets: Vec<u32>,
    /// The size of the memory for the nodes.
    pub size: usize,
    /// The nodes to compute once, and then those to compute in each run.
    pub fixed: Vec<NodeId>,
    pub repeated: Vec<NodeId>,
}

struct Builder<'a> {
    graph: &'a Graph,
    program: Program,
    /// Where the memory after the nodes ends so far.
    end: usize,
    constants: Vec<(u32, u32)>,
    /// Blocks for the results of steps, and those that are free now.
    registers: Vec<u32>,
    free: Vec<u32>,
    panel: usize,
    image: usize,
}

pub fn build(graph: &Graph, layout: Layout) -> Program {
    let mut builder = Builder {
        graph,
        program: Program {
            offsets: layout.offsets,
            ..Program::default()
        },
        end: layout.size,
        constants: Vec::new(),
        registers: Vec::new(),
        free: Vec::new(),
        panel: 0,
        image: 0,
    };
    for &id in &layout.fixed {
        builder.node(id);
    }
    builder.program.fixed = builder.program.code.len();
    for &id in &layout.repeated {
        builder.node(id);
    }
    builder.finish()
}

fn row_steps(shape: &[u32], steps: &mut [usize]) {
    let mut step = 1;
    for (slot, &size) in steps.iter_mut().zip(shape).rev() {
        *slot = step;
        step *= size as usize;
    }
}

/// Appends the loops of a move, joined where possible and in a good order.
fn add_loops(all: &mut Vec<Loop>, loops: impl IntoIterator<Item = Loop>) -> (u32, u32) {
    let first = all.len();
    for next in loops {
        if next.count == 1 {
            continue;
        }
        if all.len() > first {
            let last = all.last_mut().expect("there is one");
            if last.from == next.from * next.count && last.to == next.to * next.count {
                *last = Loop {
                    count: last.count * next.count,
                    ..next
                };
                continue;
            }
        }
        all.push(next);
    }
    if all.len() == first {
        all.push(Loop {
            count: 1,
            from: 1,
            to: 1,
        });
    }
    // The loop that costs least as the innermost one goes there.
    let cost = |l: &Loop| {
        let is_dense = l.from <= 1 && l.to <= 1;
        // Far steps leave the cache lines that are loaded.
        let is_far = l.from.max(l.to) >= LANES / 2;
        let per_element = match (is_dense, is_far) {
            (true, _) => 1.0 / LANES as f32,
            (_, false) => 1.0,
            (_, true) => 2.0,
        };
        per_element + 4.0 / l.count as f32
    };
    let new = &mut all[first..];
    let mut best = new.len() - 1;
    for i in (0..best).rev() {
        if cost(&new[i]) < cost(&new[best]) {
            best = i;
        }
    }
    new[best..].rotate_left(1);
    (first as u32, new.len() as u32)
}

impl Builder<'_> {
    fn finish(self) -> Program {
        let Builder {
            mut program,
            end,
            constants,
            ..
        } = self;
        program.panel = end;
        program.image = end + self.panel;
        // Products read a little more than their matrices.
        let size = program.image + self.image + LANES;
        program.memory = vec![Aligned([0.0; LANES]); size.div_ceil(LANES)];
        for (bits, offset) in constants {
            let start = offset as usize / LANES;
            program.memory[start..start + BLOCK].fill(Aligned([f32::from_bits(bits); LANES]));
        }
        program
    }

    fn offset(&self, id: NodeId) -> usize {
        self.program.offsets[id as usize] as usize
    }

    fn block(&mut self) -> u32 {
        let start = self.end;
        self.end += BLOCK_SIZE;
        start as u32
    }

    fn constant(&mut self, bits: u32) -> Operand {
        let known = self.constants.iter().find(|known| known.0 == bits);
        let offset = match known {
            Some(known) => known.1,
            None => {
                let offset = self.block();
                self.constants.push((bits, offset));
                offset
            }
        };
        Operand {
            offset,
            moves: false,
        }
    }

    fn moving(&self, id: NodeId) -> Operand {
        Operand {
            offset: self.offset(id) as u32,
            moves: true,
        }
    }

    /// Adds the instruction for the last steps, from `first` on.
    fn steps(&mut self, first: usize, id: NodeId) {
        self.program.code.push(Instruction::Steps {
            first: first as u32,
            count: (self.program.steps.len() - first) as u32,
            lanes: self.graph.size(id).div_ceil(LANES) as u32,
        });
    }

    fn fused(&mut self, id: NodeId, program: &graph::Fused) {
        let first = self.program.steps.len();
        self.free.clone_from(&self.registers);
        for (i, step) in program.steps.iter().enumerate() {
            let mut place = |operand| match operand {
                graph::Operand::Input(input) => self.moving(program.inputs[input as usize]),
                graph::Operand::Constant(bits) => self.constant(bits),
                graph::Operand::Step(step) => self.program.steps[first + step as usize].to,
            };
            let (element, a, b) = match *step {
                Step::Unary(operation, x) => {
                    let x = place(x);
                    (Element::Unary(operation), x, x)
                }
                Step::Binary(operation, a, b) => (Element::Binary(operation), place(a), place(b)),
            };
            // Only one step reads each result, so its block is free again.
            let mut release = |operand| {
                if let graph::Operand::Step(step) = operand {
                    self.free
                        .push(self.program.steps[first + step as usize].to.offset);
                }
            };
            match *step {
                Step::Unary(_, x) => release(x),
                Step::Binary(_, a, b) => {
                    release(a);
                    if a != b {
                        release(b);
                    }
                }
            }
            let to = if i + 1 == program.steps.len() {
                self.moving(id)
            } else {
                let offset = self.free.pop().unwrap_or_else(|| {
                    let new = self.block();
                    self.registers.push(new);
                    new
                });
                Operand {
                    offset,
                    moves: false,
                }
            };
            self.program.steps.push(MicroStep { element, to, a, b });
        }
        self.steps(first, id);
    }

    fn simple(&mut self, id: NodeId, element: Element, node: &Node) {
        let a = self.moving(node.a);
        let b = if node.b == NONE {
            a
        } else {
            self.moving(node.b)
        };
        let to = self.moving(id);
        let first = self.program.steps.len();
        self.program.steps.push(MicroStep { element, to, a, b });
        self.steps(first, id);
    }

    /// Adds a move over the axes of `shape` with these steps along each.
    fn moved(
        &mut self,
        which: Which,
        shape: &[u32],
        from: (usize, &[usize]),
        to: (usize, &[usize]),
    ) {
        let loops = shape.iter().zip(from.1).zip(to.1);
        let loops = loops.map(|((&count, &from), &to)| Loop {
            count: count as usize,
            from,
            to,
        });
        let (first, count) = add_loops(&mut self.program.loops, loops);
        self.program.code.push(Instruction::Move {
            which,
            first,
            count,
            from: from.0,
            to: to.0,
        });
    }

    fn node(&mut self, id: NodeId) {
        let graph = self.graph;
        let node = graph.node(id);
        let shape = graph.lists.get(node.shape);
        let to = self.offset(id);
        let lanes = graph.size(id).div_ceil(LANES);
        let from = if node.a == NONE {
            0
        } else {
            self.offset(node.a)
        };
        let second = if node.b == NONE {
            0
        } else {
            self.offset(node.b)
        };
        let shape_of = |input| graph.shape(input);
        match node.op {
            Op::Input(_) | Op::Reshape => {}
            Op::Const(bits) => self.program.code.push(Instruction::Fill {
                to,
                lanes,
                value: f32::from_bits(bits),
            }),
            Op::Index => self.program.code.push(Instruction::Index {
                to,
                count: graph.size(id),
            }),
            Op::Unary(operation) => self.simple(id, Element::Unary(operation), &node),
            Op::Binary(operation) => self.simple(id, Element::Binary(operation), &node),
            Op::Fused(program) => self.fused(id, &graph.fused[program as usize]),
            Op::Permute(order) => {
                let x = shape_of(node.a);
                let mut steps = vec![0; x.len()];
                row_steps(x, &mut steps);
                let order = graph.lists.get(order).iter();
                let from_steps: Vec<usize> = order.map(|&axis| steps[axis as usize]).collect();
                row_steps(shape, &mut steps);
                self.moved(Which::Copy, shape, (from, &from_steps), (to, &steps));
            }
            Op::Broadcast(keep) => {
                let x = shape_of(node.a);
                let mut steps = vec![0; shape.len()];
                let mut from_steps = vec![0; shape.len()];
                row_steps(x, &mut steps[..x.len()]);
                for (&axis, &step) in graph.lists.get(keep).iter().zip(&steps) {
                    from_steps[axis as usize] = step;
                }
                row_steps(shape, &mut steps);
                self.moved(Which::Copy, shape, (from, &from_steps), (to, &steps));
            }
            Op::Reduce(reduction, axes) => {
                let x = shape_of(node.a);
                let axes = graph.lists.get(axes);
                let mut steps = vec![0; x.len()];
                let mut to_steps = vec![0; x.len()];
                row_steps(shape, &mut steps[..shape.len()]);
                let kept = (0..x.len()).filter(|&axis| !axes.contains(&(axis as u32)));
                for (axis, &step) in kept.zip(&steps) {
                    to_steps[axis] = step;
                }
                row_steps(x, &mut steps);
                let (which, value) = match reduction {
                    Reduction::Sum => (Which::Sum, 0.0),
                    Reduction::Max => (Which::Largest, f32::NEG_INFINITY),
                };
                self.program
                    .code
                    .push(Instruction::Fill { to, lanes, value });
                self.moved(which, x, (from, &steps), (to, &to_steps));
            }
            Op::Pick { axis, at } => {
                let (axis, at) = (axis as usize, at as usize);
                let mut steps = vec![0; shape.len() + 1];
                row_steps(shape_of(node.a), &mut steps);
                let start = from + at * steps.remove(axis);
                let mut to_steps = vec![0; shape.len()];
                row_steps(shape, &mut to_steps);
                self.moved(Which::Copy, shape, (start, &steps), (to, &to_steps));
            }
            Op::Place { axis, at } => {
                let (axis, at) = (axis as usize, at as usize);
                let x = shape_of(node.a);
                let mut steps = vec![0; shape.len()];
                row_steps(shape, &mut steps);
                let start = to + at * steps.remove(axis);
                let mut from_steps = vec![0; x.len()];
                row_steps(x, &mut from_steps);
                let value = 0.0;
                self.program
                    .code
                    .push(Instruction::Fill { to, lanes, value });
                self.moved(Which::Copy, x, (from, &from_steps), (start, &steps));
            }
            Op::Matmul(left, right) => {
                let rank = shape.len();
                let inner = shape_of(node.a)[if left { rank - 2 } else { rank - 1 }];
                let sizes = Sizes {
                    rows: shape[rank - 2] as usize,
                    inner: inner as usize,
                    columns: shape[rank - 1] as usize,
                };
                self.panel = self.panel.max(sizes.inner * 2 * LANES);
                self.program.code.push(Instruction::Multiply {
                    batches: shape[..rank - 2].iter().product::<u32>() as usize,
                    sizes,
                    flipped: [left, right],
                    a: from,
                    b: second,
                    to,
                });
            }
            Op::Gather => {
                let rows = shape_of(node.a)[0] as usize;
                self.program.code.push(Instruction::Gather {
                    table: from,
                    rows,
                    width: graph.size(node.a) / rows,
                    positions: second,
                    count: graph.size(node.b),
                    to,
                });
            }
            Op::Scatter => {
                let rows = shape[0] as usize;
                let value = 0.0;
                self.program
                    .code
                    .push(Instruction::Fill { to, lanes, value });
                self.program.code.push(Instruction::Scatter {
                    positions: from,
                    count: graph.size(node.a),
                    values: second,
                    rows,
                    width: graph.size(id) / rows,
                    to,
                });
            }
            Op::Softmax { log } => {
                let width = shape[shape.len() - 1] as usize;
                self.program.code.push(Instruction::Softmax {
                    from,
                    to,
                    rows: graph.size(id) / width,
                    width,
                    log,
                });
            }
            Op::Conv(window) => {
                self.convolution(Part::Result, [node.a, node.b, id], window);
            }
            Op::ConvImages(window) => {
                let value = 0.0;
                self.program
                    .code
                    .push(Instruction::Fill { to, lanes, value });
                self.convolution(Part::Images, [id, node.b, node.a], window);
            }
            Op::ConvFilters(window) => {
                let value = 0.0;
                self.program
                    .code
                    .push(Instruction::Fill { to, lanes, value });
                self.convolution(Part::Filters, [node.a, id, node.b], window);
            }
        }
    }

    fn convolution(&mut self, part: Part, nodes: [NodeId; 3], window: Window) {
        let sizes = nodes.map(|id| {
            let shape = self.graph.shape(id);
            [0, 1, 2, 3].map(|axis| shape[axis] as usize)
        });
        let [images, filters, result] = nodes.map(|id| self.offset(id));
        let [image_sizes, filter_sizes, result_sizes] = sizes;
        let taps: usize = filter_sizes[1..].iter().product();
        let chunk = (MOST_PLACES / result_sizes[3]).clamp(1, result_sizes[2]);
        let places = chunk * result_sizes[3];
        let inner = match part {
            Part::Result => taps,
            Part::Images => filter_sizes[0],
            Part::Filters => places,
        };
        self.panel = self.panel.max(inner * 2 * LANES);
        self.image = self.image.max((taps * places).next_multiple_of(LANES));
        let number = self.program.convolutions.len() as u32;
        self.program.convolutions.push(Convolution {
            part,
            images,
            filters,
            result,
            image_sizes,
            filter_sizes,
            result_sizes,
            window,
            chunk,
        });
        self.program.code.push(Instruction::Convolve(number));
    }
}

/// Whether an operation needs its inputs to be checked while it runs.
pub fn can_fail(op: Op) -> bool {
    matches!(op, Op::Gather | Op::Scatter)
}

const _: () = {
    // The steps rely on these being small.
    assert!(size_of::<Unary>() == 1 && size_of::<Binary>() == 1);
};
