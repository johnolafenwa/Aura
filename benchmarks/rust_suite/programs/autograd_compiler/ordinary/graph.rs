//! The graph: a list of nodes, each after its inputs.

use std::fmt::{self, Display, Formatter};

use crate::elements::{Binary, Unary};
use crate::numbers::constant;
use crate::syntax::Brackets;

pub type NodeId = usize;
pub type Shape = Vec<usize>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reduction {
    Sum,
    Max,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Input(String),
    Const(f32),
    Index,
    Unary(Unary),
    Binary(Binary),
    Reduce(Reduction, Vec<usize>),
    Permute(Vec<usize>),
    Reshape,
    Broadcast(Vec<usize>),
    Pick {
        axis: usize,
        at: usize,
    },
    Place {
        axis: usize,
        at: usize,
    },
    /// Whether each side is transposed.
    Matmul(bool, bool),
    Gather,
    Scatter,
    Softmax {
        log: bool,
    },
    Conv(Window),
    ConvImages(Window),
    ConvFilters(Window),
    Fused(Vec<Step>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub stride: usize,
    pub pad: usize,
}

/// One operation of a fused node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Unary(Unary, Operand),
    Binary(Binary, Operand, Operand),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operand {
    Input(usize),
    Step(usize),
    Constant(f32),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub op: Op,
    pub inputs: Vec<NodeId>,
    pub shape: Shape,
}

#[derive(Clone, Debug)]
pub struct Output {
    pub label: String,
    pub node: NodeId,
}

#[derive(Clone, Debug)]
pub struct Graph {
    pub function: String,
    pub nodes: Vec<Node>,
    pub outputs: Vec<Output>,
}

/// The axes from 0 to `rank` that are not in `axes`.
pub fn other_axes(rank: usize, axes: &[usize]) -> Vec<usize> {
    (0..rank).filter(|axis| !axes.contains(axis)).collect()
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Input(_) => "input",
            Op::Const(_) => "const",
            Op::Index => "index",
            Op::Unary(operation) => operation.name(),
            Op::Binary(operation) => operation.name(),
            Op::Reduce(Reduction::Sum, _) => "sum",
            Op::Reduce(Reduction::Max, _) => "max_over",
            Op::Permute(_) => "permute",
            Op::Reshape => "reshape",
            Op::Broadcast(_) => "broadcast",
            Op::Pick { .. } => "pick",
            Op::Place { .. } => "place",
            Op::Matmul(..) => "matmul",
            Op::Gather => "gather",
            Op::Scatter => "scatter",
            Op::Softmax { log: false } => "softmax",
            Op::Softmax { log: true } => "log_softmax",
            Op::Conv(_) => "conv",
            Op::ConvImages(_) => "conv_images",
            Op::ConvFilters(_) => "conv_filters",
            Op::Fused(_) => "fused",
        }
    }

    /// Whether this is one operation on each element.
    pub fn is_simple(&self) -> bool {
        matches!(self, Op::Unary(_) | Op::Binary(_))
    }
}

impl Step {
    pub fn operands(&self) -> impl Iterator<Item = Operand> {
        let (first, second) = match *self {
            Step::Unary(_, x) => (x, None),
            Step::Binary(_, a, b) => (a, Some(b)),
        };
        [Some(first), second].into_iter().flatten()
    }
}

impl Node {
    /// The number of elements.
    pub fn size(&self) -> usize {
        self.shape.iter().product()
    }
}

impl Graph {
    pub fn new(function: &str) -> Self {
        Graph {
            function: function.to_string(),
            nodes: Vec::new(),
            outputs: Vec::new(),
        }
    }

    pub fn push(&mut self, node: Node) -> NodeId {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    pub fn add(&mut self, op: Op, inputs: Vec<NodeId>, shape: Shape) -> NodeId {
        self.push(Node { op, inputs, shape })
    }

    pub fn shape(&self, node: NodeId) -> &Shape {
        &self.nodes[node].shape
    }

    pub fn constant(&mut self, value: f32, shape: Shape) -> NodeId {
        self.add(Op::Const(value), vec![], shape)
    }

    /// A constant in the shape of another node.
    pub fn constant_like(&mut self, value: f32, node: NodeId) -> NodeId {
        self.constant(value, self.shape(node).clone())
    }

    pub fn unary(&mut self, operation: Unary, x: NodeId) -> NodeId {
        self.add(Op::Unary(operation), vec![x], self.shape(x).clone())
    }

    pub fn binary(&mut self, operation: Binary, a: NodeId, b: NodeId) -> NodeId {
        self.add(Op::Binary(operation), vec![a, b], self.shape(a).clone())
    }

    pub fn permute(&mut self, x: NodeId, order: Vec<usize>) -> NodeId {
        let shape = order.iter().map(|&axis| self.shape(x)[axis]).collect();
        self.add(Op::Permute(order), vec![x], shape)
    }

    pub fn reshape(&mut self, x: NodeId, shape: Shape) -> NodeId {
        self.add(Op::Reshape, vec![x], shape)
    }

    pub fn broadcast(&mut self, x: NodeId, keep: Vec<usize>, shape: Shape) -> NodeId {
        self.add(Op::Broadcast(keep), vec![x], shape)
    }

    pub fn reduce(&mut self, reduction: Reduction, x: NodeId, axes: Vec<usize>) -> NodeId {
        let shape = self.shape(x);
        let rest = other_axes(shape.len(), &axes);
        let shape = rest.iter().map(|&axis| shape[axis]).collect();
        self.add(Op::Reduce(reduction, axes), vec![x], shape)
    }

    /// The parameters: their nodes and names.
    pub fn inputs(&self) -> impl Iterator<Item = (NodeId, &str)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(id, node)| match &node.op {
                Op::Input(name) => Some((id, name.as_str())),
                _ => None,
            })
    }
}

impl Display for Operand {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Operand::Input(i) => write!(f, "a{i}"),
            Operand::Step(i) => write!(f, "t{i}"),
            Operand::Constant(value) => f.write_str(&constant(*value)),
        }
    }
}

impl Display for Step {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Step::Unary(operation, x) => write!(f, "{} {x}", operation.name()),
            Step::Binary(operation, a, b) => write!(f, "{} {a} {b}", operation.name()),
        }
    }
}

/// The operation, inputs, attributes and shape, as after `%<id> = `.
impl Display for Node {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(self.op.name())?;
        for (i, input) in self.inputs.iter().enumerate() {
            write!(f, " %{input}")?;
            if let Op::Matmul(left, right) = self.op {
                if [left, right][i] {
                    f.write_str("'")?;
                }
            }
        }
        match &self.op {
            Op::Input(name) => write!(f, " {name}")?,
            Op::Const(value) => write!(f, " {}", constant(*value))?,
            Op::Reduce(_, axes) => write!(f, " axes={}", Brackets(axes))?,
            Op::Permute(order) => write!(f, " order={}", Brackets(order))?,
            Op::Broadcast(keep) => write!(f, " keep={}", Brackets(keep))?,
            Op::Pick { axis, at } | Op::Place { axis, at } => write!(f, " axis={axis} at={at}")?,
            Op::Conv(window) | Op::ConvImages(window) | Op::ConvFilters(window) => {
                write!(f, " stride={} pad={}", window.stride, window.pad)?;
            }
            Op::Fused(steps) => {
                for (i, step) in steps.iter().enumerate() {
                    let before = if i == 0 { " {" } else { ";" };
                    write!(f, "{before} t{i} = {step}")?;
                }
                f.write_str(" }")?;
            }
            _ => {}
        }
        write!(f, " : {}", Brackets(&self.shape))
    }
}

impl Display for Graph {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        writeln!(f, "graph {} nodes={}", self.function, self.nodes.len())?;
        for (id, node) in self.nodes.iter().enumerate() {
            writeln!(f, "%{id} = {node}")?;
        }
        for output in &self.outputs {
            writeln!(f, "output {} %{}", output.label, output.node)?;
        }
        Ok(())
    }
}
