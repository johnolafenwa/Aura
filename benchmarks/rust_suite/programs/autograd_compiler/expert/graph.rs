//! The graph: a list of small nodes, each after its inputs.

use crate::elements::{Binary, Unary};
use crate::lists::{ListId, Lists};
use crate::text::Text;

pub type NodeId = u32;
/// The input of a node that has fewer.
pub const NONE: NodeId = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reduction {
    Sum,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// The parameter with this number, which is also the number of the node.
    Input(u32),
    /// The bits of the value. There is only one NaN.
    Const(u32),
    Index,
    Unary(Unary),
    Binary(Binary),
    Reduce(Reduction, ListId),
    Permute(ListId),
    Reshape,
    Broadcast(ListId),
    Pick {
        axis: u32,
        at: u32,
    },
    Place {
        axis: u32,
        at: u32,
    },
    Matmul(bool, bool),
    Gather,
    Scatter,
    Softmax {
        log: bool,
    },
    Conv(Window),
    ConvImages(Window),
    ConvFilters(Window),
    /// The number of a program in `Graph::fused`, which also has the inputs.
    Fused(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window {
    pub stride: u32,
    pub pad: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Unary(Unary, Operand),
    Binary(Binary, Operand, Operand),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Input(u32),
    Step(u32),
    /// The bits of a value.
    Constant(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fused {
    pub steps: Vec<Step>,
    pub inputs: Vec<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub op: Op,
    pub a: NodeId,
    pub b: NodeId,
    pub shape: ListId,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    /// The parameter whose gradient this is, or nothing for the value.
    pub gradient_of: Option<u32>,
    pub node: NodeId,
}

#[derive(Default)]
pub struct Graph {
    pub function: String,
    pub parameters: Vec<String>,
    pub nodes: Vec<Node>,
    pub fused: Vec<Fused>,
    pub outputs: Vec<Output>,
    pub lists: Lists,
}

/// The bits of a constant.
pub fn bits(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

/// Runs `make` on an empty list and gives the id of what it leaves there.
pub fn build_list(lists: &mut Lists, make: impl FnOnce(&Lists, &mut Vec<u32>)) -> ListId {
    thread_local! {
        static SPARE: std::cell::Cell<Vec<u32>> = const { std::cell::Cell::new(Vec::new()) };
    }
    let mut list = SPARE.take();
    list.clear();
    make(lists, &mut list);
    let id = lists.id(&list);
    SPARE.set(list);
    id
}

impl Op {
    pub fn name(self) -> &'static str {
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

    pub fn is_simple(self) -> bool {
        matches!(self, Op::Unary(_) | Op::Binary(_))
    }
}

impl Graph {
    pub fn add(&mut self, op: Op, a: NodeId, b: NodeId, shape: ListId) -> NodeId {
        self.push(Node { op, a, b, shape })
    }

    pub fn push(&mut self, node: Node) -> NodeId {
        self.nodes.push(node);
        self.nodes.len() as NodeId - 1
    }

    pub fn node(&self, id: NodeId) -> Node {
        self.nodes[id as usize]
    }

    pub fn shape_id(&self, id: NodeId) -> ListId {
        self.node(id).shape
    }

    pub fn shape(&self, id: NodeId) -> &[u32] {
        self.lists.get(self.shape_id(id))
    }

    pub fn size(&self, id: NodeId) -> usize {
        self.lists.size(self.shape_id(id))
    }

    /// The value of a constant node.
    pub fn value(&self, id: NodeId) -> Option<f32> {
        match self.node(id).op {
            Op::Const(bits) => Some(f32::from_bits(bits)),
            _ => None,
        }
    }

    pub fn constant(&mut self, value: f32, shape: ListId) -> NodeId {
        self.add(Op::Const(bits(value)), NONE, NONE, shape)
    }

    /// A constant in the shape of another node.
    pub fn constant_like(&mut self, value: f32, id: NodeId) -> NodeId {
        self.constant(value, self.shape_id(id))
    }

    pub fn unary(&mut self, operation: Unary, x: NodeId) -> NodeId {
        self.add(Op::Unary(operation), x, NONE, self.shape_id(x))
    }

    pub fn binary(&mut self, operation: Binary, a: NodeId, b: NodeId) -> NodeId {
        self.add(Op::Binary(operation), a, b, self.shape_id(a))
    }

    pub fn permute(&mut self, x: NodeId, order: ListId) -> NodeId {
        let from = self.shape_id(x);
        let shape = build_list(&mut self.lists, |lists, new| {
            let from = lists.get(from);
            new.extend(lists.get(order).iter().map(|&axis| from[axis as usize]));
        });
        self.add(Op::Permute(order), x, NONE, shape)
    }

    pub fn reshape(&mut self, x: NodeId, shape: ListId) -> NodeId {
        self.add(Op::Reshape, x, NONE, shape)
    }

    pub fn broadcast(&mut self, x: NodeId, keep: ListId, shape: ListId) -> NodeId {
        self.add(Op::Broadcast(keep), x, NONE, shape)
    }

    pub fn reduce(&mut self, reduction: Reduction, x: NodeId, axes: ListId) -> NodeId {
        let from = self.shape_id(x);
        let shape = build_list(&mut self.lists, |lists, new| {
            let axes = lists.get(axes);
            let sizes = (0..).zip(lists.get(from));
            new.extend(
                sizes
                    .filter(|(axis, _)| !axes.contains(axis))
                    .map(|(_, &n)| n),
            );
        });
        self.add(Op::Reduce(reduction, axes), x, NONE, shape)
    }

    /// The axes of a tensor with this number of axes that are not in `axes`.
    pub fn other_axes(&mut self, rank: usize, axes: ListId) -> ListId {
        build_list(&mut self.lists, |lists, new| {
            let axes = lists.get(axes);
            new.extend((0..rank as u32).filter(|axis| !axes.contains(axis)));
        })
    }

    /// How many elements of `shape` go into each sum over `axes`.
    pub fn count(&self, shape: ListId, axes: ListId) -> usize {
        let shape = self.lists.get(shape);
        let axes = self.lists.get(axes).iter();
        axes.map(|&axis| shape[axis as usize] as usize).product()
    }

    /// Calls `visit` for each input of a node, in order.
    pub fn each_input(&self, node: &Node, mut visit: impl FnMut(NodeId)) {
        if let Op::Fused(program) = node.op {
            for &input in &self.fused[program as usize].inputs {
                visit(input);
            }
            return;
        }
        if node.a != NONE {
            visit(node.a);
            if node.b != NONE {
                visit(node.b);
            }
        }
    }

    pub fn write(&self, text: &mut Text) {
        text.word("graph ");
        text.word(&self.function);
        text.word(" nodes=");
        text.number(self.nodes.len());
        text.word("\n");
        for (id, node) in self.nodes.iter().enumerate() {
            text.word("%");
            text.number(id);
            text.word(" = ");
            text.word(node.op.name());
            self.write_details(node, text);
            text.word(" : ");
            text.brackets(self.lists.get(node.shape));
            text.word("\n");
        }
        for output in &self.outputs {
            text.word("output ");
            self.write_label(output, text);
            text.word(" %");
            text.number(output.node as usize);
            text.word("\n");
        }
    }

    pub fn write_label(&self, output: &Output, text: &mut Text) {
        match output.gradient_of {
            Some(parameter) => {
                text.word("grad ");
                text.word(&self.parameters[parameter as usize]);
            }
            None => text.word("value"),
        }
    }

    /// The inputs and attributes of a node.
    fn write_details(&self, node: &Node, text: &mut Text) {
        let flipped = match node.op {
            Op::Matmul(left, right) => [left, right],
            _ => [false; 2],
        };
        let mut side = 0;
        self.each_input(node, |input| {
            text.word(" %");
            text.number(input as usize);
            if side < 2 && flipped[side] {
                text.word("'");
            }
            side += 1;
        });
        match node.op {
            Op::Input(parameter) => {
                text.word(" ");
                text.word(&self.parameters[parameter as usize]);
            }
            Op::Const(bits) => {
                text.word(" ");
                text.constant(bits);
            }
            Op::Reduce(_, axes) => {
                text.word(" axes=");
                text.brackets(self.lists.get(axes));
            }
            Op::Permute(order) => {
                text.word(" order=");
                text.brackets(self.lists.get(order));
            }
            Op::Broadcast(keep) => {
                text.word(" keep=");
                text.brackets(self.lists.get(keep));
            }
            Op::Pick { axis, at } | Op::Place { axis, at } => {
                text.word(" axis=");
                text.number(axis as usize);
                text.word(" at=");
                text.number(at as usize);
            }
            Op::Conv(window) | Op::ConvImages(window) | Op::ConvFilters(window) => {
                text.word(" stride=");
                text.number(window.stride as usize);
                text.word(" pad=");
                text.number(window.pad as usize);
            }
            Op::Fused(program) => self.fused[program as usize].write(text),
            _ => {}
        }
    }
}

impl Fused {
    fn write(&self, text: &mut Text) {
        let operand = |text: &mut Text, operand| match operand {
            Operand::Input(i) => {
                text.word(" a");
                text.number(i as usize);
            }
            Operand::Step(i) => {
                text.word(" t");
                text.number(i as usize);
            }
            Operand::Constant(bits) => {
                text.word(" ");
                text.constant(bits);
            }
        };
        for (i, step) in self.steps.iter().enumerate() {
            text.word(if i == 0 { " { t" } else { "; t" });
            text.number(i);
            text.word(" = ");
            match *step {
                Step::Unary(operation, x) => {
                    text.word(operation.name());
                    operand(text, x);
                }
                Step::Binary(operation, a, b) => {
                    text.word(operation.name());
                    operand(text, a);
                    operand(text, b);
                }
            }
        }
        text.word(" }");
    }
}
