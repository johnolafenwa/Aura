//! Runs a graph, trains it, and checks its gradients.

use std::fmt::{self, Display, Formatter};

use crate::graph::{Graph, NodeId, Op};
use crate::numbers::fixed;
use crate::plan::{plan, Plan};
use crate::program::{build, can_fail, Convolution, Instruction, Layout, Part, Program, Which};
use crate::simd::{self, Matrix, Sizes, LANES};

/// A position that is not in the table of a `gather` or `scatter`.
#[derive(Debug)]
pub struct OutsideTable {
    position: f32,
    rows: usize,
}

impl Display for OutsideTable {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let position = fixed(self.position.into(), 4);
        let rows = self.rows;
        write!(f, "position {position} is outside a table of {rows} rows")
    }
}

/// The row of a table that `position` names.
fn table_row(position: f32, rows: usize) -> Result<usize, OutsideTable> {
    let row = position as usize;
    if row < rows && row as f32 == position {
        Ok(row)
    } else {
        Err(OutsideTable { position, rows })
    }
}

impl Program {
    /// Computes the nodes that do not depend on inputs.
    fn run_fixed(&mut self) -> Result<(), OutsideTable> {
        self.run_range(0, self.fixed)
    }

    fn run(&mut self) -> Result<(), OutsideTable> {
        self.run_range(self.fixed, self.code.len())
    }

    fn run_range(&mut self, first: usize, end: usize) -> Result<(), OutsideTable> {
        let memory = self.memory.as_mut_ptr().cast::<f32>();
        for instruction in &self.code[first..end] {
            // SAFETY: `build` makes instructions only for nodes that lie in the
            // memory, and a node overlaps an input only if it works on each element.
            unsafe { self.execute(instruction, memory)? };
        }
        Ok(())
    }

    unsafe fn execute(
        &self,
        instruction: &Instruction,
        memory: *mut f32,
    ) -> Result<(), OutsideTable> {
        match *instruction {
            Instruction::Steps {
                first,
                count,
                lanes,
            } => {
                let steps = &self.steps[first as usize..][..count as usize];
                simd::run_steps(memory, steps, lanes as usize);
            }
            Instruction::Fill { to, lanes, value } => {
                std::slice::from_raw_parts_mut(memory.add(to), lanes * LANES).fill(value);
            }
            Instruction::Index { to, count } => {
                for i in 0..count {
                    *memory.add(to + i) = i as f32;
                }
            }
            Instruction::Move {
                which,
                first,
                count,
                from,
                to,
            } => {
                let loops = &self.loops[first as usize..][..count as usize];
                let (from, to) = (memory.add(from).cast_const(), memory.add(to));
                match which {
                    Which::Copy => simd::copy(loops, from, to),
                    Which::Sum => simd::add_up(loops, from, to),
                    Which::Largest => simd::keep_largest(loops, from, to),
                }
            }
            Instruction::Multiply {
                batches,
                sizes,
                flipped,
                a,
                b,
                to,
            } => {
                let Sizes {
                    rows,
                    inner,
                    columns,
                } = sizes;
                let matrix = |start: usize, rows, columns, flipped| Matrix {
                    start: memory.add(start),
                    row: if flipped { 1 } else { columns },
                    column: if flipped { rows } else { 1 },
                };
                for i in 0..batches {
                    let a = matrix(a + i * rows * inner, rows, inner, flipped[0]);
                    let b = matrix(b + i * inner * columns, inner, columns, flipped[1]);
                    let out = memory.add(to + i * rows * columns);
                    simd::multiply(sizes, a, b, out, columns, false, memory.add(self.panel));
                }
            }
            Instruction::Gather {
                table,
                rows,
                width,
                positions,
                count,
                to,
            } => {
                for i in 0..count {
                    let row = table_row(*memory.add(positions + i), rows)?;
                    let from = memory.add(table + row * width);
                    std::ptr::copy_nonoverlapping(from, memory.add(to + i * width), width);
                }
            }
            Instruction::Scatter {
                positions,
                count,
                values,
                rows,
                width,
                to,
            } => {
                for i in 0..count {
                    let row = table_row(*memory.add(positions + i), rows)?;
                    let from = std::slice::from_raw_parts(memory.add(values + i * width), width);
                    let to = std::slice::from_raw_parts_mut(memory.add(to + row * width), width);
                    for (y, x) in to.iter_mut().zip(from) {
                        *y += x;
                    }
                }
            }
            Instruction::Softmax {
                from,
                to,
                rows,
                width,
                log,
            } => simd::softmax(memory.add(from), memory.add(to), rows, width, log),
            Instruction::Convolve(number) => {
                self.convolve(&self.convolutions[number as usize], memory);
            }
        }
        Ok(())
    }

    unsafe fn convolve(&self, convolution: &Convolution, memory: *mut f32) {
        let &Convolution {
            part,
            image_sizes,
            filter_sizes,
            result_sizes,
            chunk,
            ..
        } = convolution;
        let [batch, channels, height, width] = image_sizes;
        let taps = channels * filter_sizes[2] * filter_sizes[3];
        let [_, filters, rows, columns] = result_sizes;
        let places = rows * columns;
        let panel = memory.add(self.panel);
        let work = memory.add(self.image);
        let filter = memory.add(convolution.filters);
        for image in 0..batch {
            let pixels = memory.add(convolution.images + image * channels * height * width);
            for first in (0..rows).step_by(chunk) {
                let count = chunk.min(rows - first);
                let size = count * columns;
                let start = image * filters * places + first * columns;
                let result = memory.add(convolution.result + start);
                // Tensors with a row for each filter.
                let filter_rows = Matrix {
                    start: filter,
                    row: taps,
                    column: 1,
                };
                let result_rows = Matrix {
                    start: result,
                    row: places,
                    column: 1,
                };
                match part {
                    Part::Result => {
                        convolution.spread(first, count, pixels, work);
                        let sizes = Sizes {
                            rows: filters,
                            inner: taps,
                            columns: size,
                        };
                        let b = Matrix {
                            start: work,
                            row: size,
                            column: 1,
                        };
                        simd::multiply(sizes, filter_rows, b, result, places, false, panel);
                    }
                    Part::Images => {
                        let sizes = Sizes {
                            rows: taps,
                            inner: filters,
                            columns: size,
                        };
                        let a = Matrix {
                            start: filter,
                            row: 1,
                            column: taps,
                        };
                        simd::multiply(sizes, a, result_rows, work, size, false, panel);
                        convolution.each_run(first, count, |tap, place, x, n, step| {
                            let from = work.add(tap * size + place);
                            let to = pixels.add(x);
                            for i in 0..n {
                                *to.add(i * step) += *from.add(i);
                            }
                        });
                    }
                    Part::Filters => {
                        convolution.spread(first, count, pixels, work);
                        let sizes = Sizes {
                            rows: filters,
                            inner: size,
                            columns: taps,
                        };
                        let b = Matrix {
                            start: work,
                            row: 1,
                            column: size,
                        };
                        simd::multiply(sizes, result_rows, b, filter, taps, true, panel);
                    }
                }
            }
        }
    }
}

impl Convolution {
    /// Writes a row for each element of a filter: the pixels under it at each place
    /// in `count` rows of the result.
    unsafe fn spread(&self, first: usize, count: usize, pixels: *const f32, work: *mut f32) {
        let taps: usize = self.filter_sizes[1..].iter().product();
        let size = count * self.result_sizes[3];
        std::slice::from_raw_parts_mut(work, taps * size).fill(0.0);
        self.each_run(first, count, |tap, place, x, n, step| {
            let out = work.add(tap * size + place);
            let x = pixels.add(x);
            for i in 0..n {
                *out.add(i) = *x.add(i * step);
            }
        });
    }

    /// For `count` rows of a result from `first` on: calls `visit` for each
    /// element of a filter and each row where it is over the image, with
    /// the number of the element, the first place in these rows, the first
    /// pixel, their count, and the step between pixels.
    #[inline(always)]
    fn each_run(
        &self,
        first: usize,
        count: usize,
        mut visit: impl FnMut(usize, usize, usize, usize, usize),
    ) {
        let [_, channels, height, width] = self.image_sizes;
        let [_, _, tall, wide] = self.filter_sizes;
        let columns = self.result_sizes[3];
        let stride = self.window.stride as usize;
        let pad = self.window.pad as usize;
        // The places from which position `at` of the filter is inside `size`.
        let inside = |at: usize, size: usize, places: usize| {
            let start = pad.saturating_sub(at).div_ceil(stride);
            let end = (size + pad).saturating_sub(at).div_ceil(stride);
            (start.min(places), end.min(places))
        };
        for channel in 0..channels {
            for u in 0..tall {
                let (top, bottom) = inside(u, height, first + count);
                for v in 0..wide {
                    let (left, right) = inside(v, width, columns);
                    if left >= right {
                        continue;
                    }
                    let tap = (channel * tall + u) * wide + v;
                    for row in top.max(first)..bottom {
                        let line = channel * height + row * stride + u - pad;
                        let pixel = line * width + left * stride + v - pad;
                        let place = (row - first) * columns + left;
                        visit(tap, place, pixel, right - left, stride);
                    }
                }
            }
        }
    }
}

/// A graph that is ready to run. Its inputs are the first nodes and keep their values.
pub struct Machine {
    pub plan: Plan,
    program: Program,
    inputs: usize,
    value: NodeId,
    /// The inputs that have gradients, and the nodes of these.
    pub gradients: Vec<(NodeId, NodeId)>,
    /// Whether a gradient is in the place of an input.
    has_shared_gradient: bool,
    has_fixed: bool,
    /// Whether the results fit the present inputs.
    is_current: bool,
}

impl Machine {
    /// Prepares a graph whose inputs hold zeros.
    pub fn new(graph: &Graph) -> Self {
        let plan = plan(graph);
        let inputs = graph.parameters.len();
        let depends = dependents(graph, |id| id < inputs || can_fail(graph.nodes[id].op));
        let mut layout = Layout {
            offsets: plan
                .entries
                .iter()
                .map(|entry| entry.offset as u32)
                .collect(),
            size: plan.arena,
            fixed: Vec::new(),
            repeated: Vec::new(),
        };
        // What does not depend on inputs gets a place of its own and stays there.
        for (id, node) in graph.nodes.iter().enumerate().skip(inputs) {
            // What can fail is repeated, so that the first error is in the order of the nodes.
            if depends[id] {
                layout.repeated.push(id as NodeId);
                continue;
            }
            layout.fixed.push(id as NodeId);
            if node.op == Op::Reshape {
                layout.offsets[id] = layout.offsets[node.a as usize];
            } else {
                layout.offsets[id] = layout.size as u32;
                layout.size += graph.size(id as NodeId).next_multiple_of(LANES);
            }
        }
        // A `reshape` of an input lies in it.
        let end_of_inputs = plan.entries[..inputs]
            .last()
            .map_or(0, |last| last.offset + last.size);
        let gradients: Vec<(NodeId, NodeId)> = graph
            .outputs
            .iter()
            .filter_map(|output| Some((output.gradient_of?, output.node)))
            .collect();
        Machine {
            has_shared_gradient: gradients
                .iter()
                .any(|&(_, node)| (layout.offsets[node as usize] as usize) < end_of_inputs),
            gradients,
            program: build(graph, layout),
            inputs,
            value: graph.outputs[0].node,
            plan,
            has_fixed: false,
            is_current: false,
        }
    }

    /// Prepares another graph of the same function with the same inputs.
    pub fn with_graph(&self, graph: &Graph) -> Self {
        let mut other = Machine::new(graph);
        for id in 0..self.inputs as NodeId {
            other.input_mut(id).copy_from_slice(self.tensor(id));
        }
        other
    }

    fn pointer(&self, id: NodeId) -> *const f32 {
        let memory = self.program.memory.as_ptr().cast::<f32>();
        // SAFETY: every node lies in the memory.
        unsafe { memory.add(self.program.offsets[id as usize] as usize) }
    }

    fn pointer_mut(&mut self, id: NodeId) -> *mut f32 {
        let offset = self.program.offsets[id as usize] as usize;
        // SAFETY: every node lies in the memory.
        unsafe { self.program.memory.as_mut_ptr().cast::<f32>().add(offset) }
    }

    pub fn tensor(&self, id: NodeId) -> &[f32] {
        let size = self.plan.entries[id as usize].size;
        // SAFETY: every node lies in the memory, which is initialized.
        unsafe { std::slice::from_raw_parts(self.pointer(id), size) }
    }

    pub fn input_mut(&mut self, id: NodeId) -> &mut [f32] {
        assert!((id as usize) < self.inputs);
        self.is_current = false;
        let size = self.plan.entries[id as usize].size;
        // SAFETY: every node lies in the memory, which is initialized.
        unsafe { std::slice::from_raw_parts_mut(self.pointer_mut(id), size) }
    }

    /// The first element of the first output.
    pub fn value(&self) -> f32 {
        self.tensor(self.value)[0]
    }

    /// Computes everything, unless it was computed for these inputs before.
    pub fn run(&mut self) -> Result<(), OutsideTable> {
        if !self.is_current {
            if !self.has_fixed {
                self.program.run_fixed()?;
                self.has_fixed = true;
            }
            self.program.run()?;
            self.is_current = true;
        }
        Ok(())
    }

    /// Runs once and moves each differentiated input against its gradient.
    /// Gives the value from before the move.
    pub fn train_step(&mut self, rate: f32) -> Result<f32, OutsideTable> {
        self.run()?;
        let value = self.value();
        self.is_current = false;
        if self.has_shared_gradient {
            // A gradient may be another input itself, so all are read first.
            let slopes: Vec<Vec<f32>> = self
                .gradients
                .iter()
                .map(|&(_, node)| self.tensor(node).to_vec())
                .collect();
            for (i, slopes) in slopes.iter().enumerate() {
                let input = self.gradients[i].0;
                for (x, slope) in self.input_mut(input).iter_mut().zip(slopes) {
                    *x -= rate * slope;
                }
            }
            return Ok(value);
        }
        for i in 0..self.gradients.len() {
            let (input, node) = self.gradients[i];
            let lanes = self.plan.entries[input as usize].size.div_ceil(LANES);
            let slope = self.pointer(node);
            // SAFETY: both have this size, rounded up, and are in different places.
            unsafe { simd::descend(self.pointer_mut(input), slope, rate, lanes) };
        }
        Ok(value)
    }

    /// Compares the gradient of an input with slopes, and counts the elements
    /// where they differ.
    pub fn check_gradient(
        &mut self,
        graph: &Graph,
        input: NodeId,
        gradient: NodeId,
    ) -> Result<usize, OutsideTable> {
        const STEP: f64 = 0.01;
        self.run()?;
        let mut probe = self.probe(graph, input)?;
        let start = probe.offsets[input as usize] as usize;
        let value_at = probe.offsets[self.value as usize] as usize;
        let mut bad = 0;
        for (i, &slope) in self.tensor(gradient).iter().enumerate() {
            let before = self.tensor(input)[i];
            let mut value_for = |element: f32| {
                *probe.element(start + i) = element;
                let result = probe.run().map(|()| f64::from(*probe.element(value_at)));
                *probe.element(start + i) = before;
                result
            };
            let high = (f64::from(before) + STEP) as f32;
            let low = (f64::from(before) - STEP) as f32;
            let rise = value_for(high)? - value_for(low)?;
            let measured = rise / (f64::from(high) - f64::from(low));
            let slope = f64::from(slope);
            let allowed = 0.01 * slope.abs().max(measured.abs()).max(1.0);
            let close = (slope - measured).abs() <= allowed;
            bad += usize::from(!close);
        }
        Ok(bad)
    }

    /// A program that computes only what the value needs, and again only what
    /// depends on one input. Its nodes share no memory.
    fn probe(&self, graph: &Graph, input: NodeId) -> Result<Program, OutsideTable> {
        let count = graph.nodes.len();
        let mut needed = vec![false; count];
        needed[self.value as usize] = true;
        for id in (0..count).rev() {
            let node = &graph.nodes[id];
            // What can fail is computed too, so that the first error is the same.
            needed[id] |= can_fail(node.op);
            if needed[id] {
                graph.each_input(node, |input| needed[input as usize] = true);
            }
        }
        let depends = dependents(graph, |id| id == input as usize);
        let mut layout = Layout {
            offsets: vec![0; count],
            size: 0,
            fixed: Vec::new(),
            repeated: Vec::new(),
        };
        for (id, node) in graph.nodes.iter().enumerate() {
            if node.op == Op::Reshape {
                layout.offsets[id] = layout.offsets[node.a as usize];
            } else if needed[id] || id < self.inputs {
                layout.offsets[id] = layout.size as u32;
                layout.size += graph.size(id as NodeId).next_multiple_of(LANES);
            }
            if needed[id] {
                let list = if depends[id] {
                    &mut layout.repeated
                } else {
                    &mut layout.fixed
                };
                list.push(id as NodeId);
            }
        }
        let mut probe = build(graph, layout);
        for id in 0..self.inputs as NodeId {
            let start = probe.offsets[id as usize] as usize;
            for (i, &x) in self.tensor(id).iter().enumerate() {
                *probe.element(start + i) = x;
            }
        }
        probe.run_fixed()?;
        Ok(probe)
    }
}

impl Program {
    fn element(&mut self, offset: usize) -> &mut f32 {
        &mut self.memory[offset / LANES].0[offset % LANES]
    }
}

/// Which nodes are or depend on those that `is_source` names.
fn dependents(graph: &Graph, is_source: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut depends = Vec::with_capacity(graph.nodes.len());
    for (id, node) in graph.nodes.iter().enumerate() {
        let mut found = is_source(id);
        graph.each_input(node, |input| found |= depends[input as usize]);
        depends.push(found);
    }
    depends
}
