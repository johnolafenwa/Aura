//! Runs a planned graph in one block of memory, trains it, and checks its gradients.

use std::fmt::{self, Display, Formatter};
use std::ops::Range;

use crate::graph::{Graph, NodeId, Op, Operand, Step};
use crate::kernels::{self, Convolution, Product, Registers};
use crate::numbers::fixed;
use crate::plan::{plan, Plan};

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

/// The arena around the place of a result.
struct Around<'a> {
    before: &'a [f32],
    after: &'a [f32],
    after_start: usize,
}

impl Around<'_> {
    fn get(&self, range: Range<usize>) -> &[f32] {
        if range.start >= self.after_start {
            &self.after[range.start - self.after_start..range.end - self.after_start]
        } else {
            &self.before[range]
        }
    }
}

fn split(arena: &mut [f32], out: Range<usize>) -> (&mut [f32], Around<'_>) {
    let after_start = out.end;
    let (before, rest) = arena.split_at_mut(out.start);
    let (out, after) = rest.split_at_mut(out.len());
    let around = Around {
        before,
        after,
        after_start,
    };
    (out, around)
}

fn four(shape: &[usize]) -> [usize; 4] {
    shape.try_into().expect("a convolution has four axes")
}

/// A graph with its plan and the values of its tensors.
pub struct Executor {
    pub graph: Graph,
    pub plan: Plan,
    arena: Vec<f32>,
    registers: Registers,
}

impl Executor {
    /// Prepares a graph whose inputs hold zeros.
    pub fn new(graph: Graph) -> Self {
        let plan = plan(&graph);
        Executor {
            arena: vec![0.0; plan.arena],
            registers: Registers::default(),
            plan,
            graph,
        }
    }

    /// Prepares another graph of the same function with the same inputs.
    pub fn with_graph(&self, graph: Graph) -> Self {
        let mut other = Executor::new(graph);
        for (id, _) in self.graph.inputs() {
            // The inputs are the first nodes of every graph of a function.
            other.tensor_mut(id).copy_from_slice(self.tensor(id));
        }
        other
    }

    pub fn tensor(&self, node: NodeId) -> &[f32] {
        &self.arena[self.plan.entries[node].range()]
    }

    pub fn tensor_mut(&mut self, node: NodeId) -> &mut [f32] {
        &mut self.arena[self.plan.entries[node].range()]
    }

    pub fn input(&self, name: &str) -> Option<NodeId> {
        self.graph
            .inputs()
            .find(|(_, input)| *input == name)
            .map(|(id, _)| id)
    }

    /// The gradient of an input and the input, for each that was differentiated.
    pub fn gradients(&self) -> Vec<(NodeId, NodeId)> {
        self.graph.outputs[1..]
            .iter()
            .map(|output| {
                let name = output.label.strip_prefix("grad ");
                let input = name.and_then(|name| self.input(name));
                (output.node, input.expect("gradients are for inputs"))
            })
            .collect()
    }

    /// The first element of the first output.
    pub fn value(&self) -> f32 {
        self.tensor(self.graph.outputs[0].node)[0]
    }

    pub fn run(&mut self) -> Result<(), OutsideTable> {
        for id in 0..self.graph.nodes.len() {
            self.compute(id)?;
        }
        Ok(())
    }

    fn compute(&mut self, id: NodeId) -> Result<(), OutsideTable> {
        let node = &self.graph.nodes[id];
        let out_range = self.plan.entries[id].range();
        let input_range = |i: usize| self.plan.entries[node.inputs[i]].range();
        let input_shape = |i: usize| &self.graph.nodes[node.inputs[i]].shape[..];
        let shape = &node.shape[..];

        // Operations on each element may write over their inputs.
        let single;
        let steps = match &node.op {
            Op::Input(_) | Op::Reshape => return Ok(()),
            Op::Unary(operation) => {
                single = [Step::Unary(*operation, Operand::Input(0))];
                Some(&single[..])
            }
            Op::Binary(operation) => {
                single = [Step::Binary(
                    *operation,
                    Operand::Input(0),
                    Operand::Input(1),
                )];
                Some(&single[..])
            }
            Op::Fused(steps) => Some(&steps[..]),
            _ => None,
        };
        if let Some(steps) = steps {
            let inputs: Vec<usize> = (0..node.inputs.len())
                .map(|i| input_range(i).start)
                .collect();
            let (start, size) = (out_range.start, out_range.len());
            self.registers
                .run(&mut self.arena, steps, &inputs, start, size);
            return Ok(());
        }

        let (out, around) = split(&mut self.arena, out_range);
        let input = |i: usize| around.get(input_range(i));
        match &node.op {
            Op::Const(value) => out.fill(*value),
            Op::Index => {
                for (i, y) in out.iter_mut().enumerate() {
                    *y = i as f32;
                }
            }
            Op::Reduce(reduction, axes) => {
                kernels::reduce(*reduction, out, shape, input(0), input_shape(0), axes);
            }
            Op::Permute(order) => kernels::permute(out, shape, input(0), input_shape(0), order),
            Op::Broadcast(keep) => kernels::broadcast(out, shape, input(0), input_shape(0), keep),
            Op::Pick { axis, at } => kernels::pick(out, input(0), input_shape(0), *axis, *at),
            Op::Place { axis, at } => kernels::place(out, shape, input(0), *axis, *at),
            Op::Matmul(left, right) => {
                let rank = shape.len();
                let product = Product {
                    rows: shape[rank - 2],
                    inner: input_shape(0)[if *left { rank - 2 } else { rank - 1 }],
                    columns: shape[rank - 1],
                    left_transposed: *left,
                    right_transposed: *right,
                };
                product.run(out, input(0), input(1));
            }
            Op::Gather => {
                let rows = input_shape(0)[0];
                kernels::gather(out, input(0), rows, input(1))
                    .map_err(|position| OutsideTable { position, rows })?;
            }
            Op::Scatter => {
                let rows = shape[0];
                kernels::scatter(out, rows, input(0), input(1))
                    .map_err(|position| OutsideTable { position, rows })?;
            }
            Op::Softmax { log } => kernels::softmax(out, input(0), shape[shape.len() - 1], *log),
            Op::Conv(window) | Op::ConvImages(window) | Op::ConvFilters(window) => {
                let (images, filters, result) = match node.op {
                    Op::Conv(_) => (input_shape(0), input_shape(1), shape),
                    Op::ConvImages(_) => (shape, input_shape(1), input_shape(0)),
                    _ => (input_shape(0), shape, input_shape(1)),
                };
                let convolution = Convolution {
                    window: *window,
                    images: four(images),
                    filters: four(filters),
                    places: [result[2], result[3]],
                };
                match node.op {
                    Op::Conv(_) => convolution.result(out, input(0), input(1)),
                    Op::ConvImages(_) => convolution.images_gradient(out, input(0), input(1)),
                    _ => convolution.filters_gradient(out, input(0), input(1)),
                }
            }
            Op::Input(_) | Op::Reshape | Op::Unary(_) | Op::Binary(_) | Op::Fused(_) => {
                unreachable!("they were handled above")
            }
        }
        Ok(())
    }

    /// Runs once and moves inputs against their gradients, which `gradients` gives.
    /// Gives the value from before the move.
    pub fn train_step(
        &mut self,
        pairs: &[(NodeId, NodeId)],
        rate: f32,
    ) -> Result<f32, OutsideTable> {
        self.run()?;
        let value = self.value();
        // A gradient may be another input itself, so all are read first.
        let gradients: Vec<(Vec<f32>, NodeId)> = pairs
            .iter()
            .map(|&(gradient, input)| (self.tensor(gradient).to_vec(), input))
            .collect();
        for (gradient, input) in gradients {
            for (x, slope) in self.tensor_mut(input).iter_mut().zip(gradient) {
                *x -= rate * slope;
            }
        }
        Ok(value)
    }

    /// Compares a gradient with slopes, and counts the elements where they differ.
    pub fn check_gradient(
        &mut self,
        gradient: NodeId,
        input: NodeId,
    ) -> Result<usize, OutsideTable> {
        const STEP: f64 = 0.01;
        self.run()?;
        let slopes = self.tensor(gradient).to_vec();
        let mut bad = 0;
        for (i, slope) in slopes.into_iter().enumerate() {
            let before = self.tensor(input)[i];
            let mut value_at = |element: f32| {
                self.tensor_mut(input)[i] = element;
                let result = self.run().map(|()| f64::from(self.value()));
                self.tensor_mut(input)[i] = before;
                result
            };
            let high = (f64::from(before) + STEP) as f32;
            let low = (f64::from(before) - STEP) as f32;
            let rise = value_at(high)? - value_at(low)?;
            let measured = rise / (f64::from(high) - f64::from(low));
            let slope = f64::from(slope);
            let allowed = 0.01 * slope.abs().max(measured.abs()).max(1.0);
            let close = (slope - measured).abs() <= allowed;
            bad += usize::from(!close);
        }
        Ok(bad)
    }
}
