//! Turns a function into a graph: calls are inlined and loops unrolled.

use crate::check::matching;
use crate::elements::{Binary, Unary};
use crate::fault::{fail, Checked};
use crate::graph::{other_axes, Graph, NodeId, Op, Output, Reduction, Window};
use crate::typed::{Dim, Expr, ExprKind, Function, Program, Slot, Statement, Whole};

const MOST_STEPS: i64 = 1000;

/// What a name stands for while its function is followed.
#[derive(Clone, Copy)]
enum Meaning {
    Unset,
    Node(NodeId),
    Loop(i64),
}

struct Lowering<'a> {
    program: &'a Program,
    graph: Graph,
}

struct Frame {
    slots: Vec<Meaning>,
}

impl Frame {
    fn new(function: &Function) -> Self {
        Frame {
            slots: vec![Meaning::Unset; function.slots],
        }
    }

    fn node(&self, slot: Slot) -> NodeId {
        match self.slots[slot] {
            Meaning::Node(node) => node,
            _ => unreachable!("the checker found a value here"),
        }
    }

    fn step(&self, slot: Slot) -> i64 {
        match self.slots[slot] {
            Meaning::Loop(step) => step,
            _ => unreachable!("the checker found a loop here"),
        }
    }

    fn whole(&self, whole: &Whole) -> Checked<i64> {
        whole.evaluate(&|slot| self.step(slot))
    }
}

pub fn lower(program: &Program, function: usize) -> Checked<Graph> {
    let function = &program.functions[function];
    let mut lowering = Lowering {
        program,
        graph: Graph::new(&function.tree.name.text),
    };
    let mut frame = Frame::new(function);
    for (slot, (name, ty)) in function.values[..function.parameters].iter().enumerate() {
        let shape = program.shape(ty);
        let node = lowering.graph.add(Op::Input(name.clone()), vec![], shape);
        frame.slots[slot] = Meaning::Node(node);
    }
    let node = lowering.body(function, frame)?;
    let mut graph = lowering.graph;
    graph.outputs.push(Output {
        label: "value".to_string(),
        node,
    });
    Ok(graph)
}

impl Lowering<'_> {
    fn body(&mut self, function: &Function, mut frame: Frame) -> Checked<NodeId> {
        let result = self.block(&function.body, &mut frame)?;
        Ok(result.expect("the checker found a `return`"))
    }

    /// Follows statements, and gives the value of a `return`.
    fn block(&mut self, body: &[Statement], frame: &mut Frame) -> Checked<Option<NodeId>> {
        for statement in body {
            match statement {
                Statement::Set(slot, value) => {
                    frame.slots[*slot] = Meaning::Node(self.expression(value, frame)?);
                }
                Statement::For {
                    at,
                    slot,
                    from,
                    to,
                    body,
                } => {
                    let from = frame.whole(from)?;
                    let to = frame.whole(to)?;
                    if to - from > MOST_STEPS {
                        let message = format!("a loop has more than {MOST_STEPS} steps");
                        return fail(*at, message);
                    }
                    for step in from..to {
                        frame.slots[*slot] = Meaning::Loop(step);
                        self.block(body, frame)?;
                    }
                }
                Statement::Return(value) => return self.expression(value, frame).map(Some),
            }
        }
        Ok(None)
    }

    /// Permutes and repeats a node of type `from` to the type `to`.
    fn matched(&mut self, node: NodeId, from: &[Dim], to: &[Dim]) -> NodeId {
        let (order, keep) = matching(from, to);
        let node = match order {
            Some(order) => self.graph.permute(node, order),
            None => node,
        };
        if from.len() < to.len() {
            self.graph.broadcast(node, keep, self.program.shape(to))
        } else {
            node
        }
    }

    /// Both sides of an operation on each element, in the type of its result.
    fn sides(
        &mut self,
        left: &Expr,
        right: &Expr,
        ty: &[Dim],
        frame: &Frame,
    ) -> Checked<(NodeId, NodeId)> {
        let a = self.expression(left, frame)?;
        let b = self.expression(right, frame)?;
        let a = self.matched(a, &left.ty, ty);
        let b = self.matched(b, &right.ty, ty);
        Ok((a, b))
    }

    fn sigmoid(&mut self, x: NodeId) -> NodeId {
        let graph = &mut self.graph;
        let one = graph.constant_like(1.0, x);
        let other_one = graph.constant_like(1.0, x);
        let negated = graph.unary(Unary::Neg, x);
        let power = graph.unary(Unary::Exp, negated);
        let below = graph.binary(Binary::Add, other_one, power);
        graph.binary(Binary::Div, one, below)
    }

    fn reduced(&mut self, reduction: Reduction, x: NodeId, axes: &[usize]) -> NodeId {
        if axes.is_empty() {
            x
        } else {
            self.graph.reduce(reduction, x, axes.to_vec())
        }
    }

    fn expression(&mut self, expr: &Expr, frame: &Frame) -> Checked<NodeId> {
        let node = match &expr.kind {
            ExprKind::Number(value) => self.graph.constant(*value, vec![]),
            ExprKind::Loop(slot) => self.graph.constant(frame.step(*slot) as f32, vec![]),
            ExprKind::Value(slot) => frame.node(*slot),
            ExprKind::Unary(operation, value) => {
                let x = self.expression(value, frame)?;
                self.graph.unary(*operation, x)
            }
            ExprKind::Sigmoid(value) => {
                let x = self.expression(value, frame)?;
                self.sigmoid(x)
            }
            ExprKind::Silu(value) => {
                let x = self.expression(value, frame)?;
                let y = self.sigmoid(x);
                self.graph.binary(Binary::Mul, x, y)
            }
            ExprKind::Square(value) => {
                let x = self.expression(value, frame)?;
                self.graph.binary(Binary::Mul, x, x)
            }
            ExprKind::Binary(operation, left, right) => {
                let (a, b) = self.sides(left, right, &expr.ty, frame)?;
                self.graph.binary(*operation, a, b)
            }
            ExprKind::Less(left, right) => {
                let (a, b) = self.sides(left, right, &expr.ty, frame)?;
                self.graph.binary(Binary::Greater, b, a)
            }
            ExprKind::Matmul(left, right) => {
                let a = self.expression(left, frame)?;
                let b = self.expression(right, frame)?;
                self.matmul(a, b, self.program.shape(&expr.ty))
            }
            ExprKind::Pick {
                at,
                value,
                axis,
                position,
            } => {
                let x = self.expression(value, frame)?;
                let position = frame.whole(position)?;
                let dim = &self.program.dims[value.ty[*axis]];
                let Some(part) = usize::try_from(position).ok().filter(|&p| p < dim.size) else {
                    let message = format!(
                        "position {position} is outside dimension `{}` of size {}",
                        dim.name, dim.size
                    );
                    return fail(*at, message);
                };
                let shape = self.program.shape(&expr.ty);
                let op = Op::Pick {
                    axis: *axis,
                    at: part,
                };
                self.graph.add(op, vec![x], shape)
            }
            ExprKind::Reduce(reduction, value, axes) => {
                let x = self.expression(value, frame)?;
                self.reduced(*reduction, x, axes)
            }
            ExprKind::Mean(value, axes) => {
                let x = self.expression(value, frame)?;
                let count: usize = axes.iter().map(|&axis| self.graph.shape(x)[axis]).product();
                let sum = self.reduced(Reduction::Sum, x, axes);
                let share = self.graph.constant_like((1.0 / count as f64) as f32, sum);
                self.graph.binary(Binary::Mul, sum, share)
            }
            ExprKind::Softmax { log, value, axis } => {
                let x = self.expression(value, frame)?;
                self.softmax(x, *log, *axis)
            }
            ExprKind::Permute(value, order) => {
                let x = self.expression(value, frame)?;
                self.graph.permute(x, order.clone())
            }
            ExprKind::Reshape(value) => {
                let x = self.expression(value, frame)?;
                self.graph.reshape(x, self.program.shape(&expr.ty))
            }
            ExprKind::Rename(value) => self.expression(value, frame)?,
            ExprKind::Expand(value) => {
                let x = self.expression(value, frame)?;
                self.matched(x, &value.ty, &expr.ty)
            }
            ExprKind::Index => {
                let shape = self.program.shape(&expr.ty);
                self.graph.add(Op::Index, vec![], shape)
            }
            ExprKind::OneHot(value) => {
                let x = self.expression(value, frame)?;
                let shape = self.program.shape(&expr.ty);
                let last = shape.len() - 1;
                let graph = &mut self.graph;
                let wide = graph.broadcast(x, (0..last).collect(), shape.clone());
                let index = graph.add(Op::Index, vec![], vec![shape[last]]);
                let index = graph.broadcast(index, vec![last], shape);
                graph.binary(Binary::Equal, wide, index)
            }
            ExprKind::Gather(table, positions) => {
                let table = self.expression(table, frame)?;
                let positions = self.expression(positions, frame)?;
                let shape = self.program.shape(&expr.ty);
                self.graph.add(Op::Gather, vec![table, positions], shape)
            }
            ExprKind::Conv {
                images,
                filters,
                stride,
                pad,
            } => {
                let images = self.expression(images, frame)?;
                let filters = self.expression(filters, frame)?;
                let window = Window {
                    stride: *stride,
                    pad: *pad,
                };
                let shape = self.program.shape(&expr.ty);
                self.graph
                    .add(Op::Conv(window), vec![images, filters], shape)
            }
            ExprKind::Call(function, arguments) => {
                let function = &self.program.functions[*function];
                let mut inner = Frame::new(function);
                for (slot, argument) in arguments.iter().enumerate() {
                    inner.slots[slot] = Meaning::Node(self.expression(argument, frame)?);
                }
                self.body(function, inner)?
            }
        };
        Ok(node)
    }

    fn matmul(&mut self, a: NodeId, b: NodeId, shape: Vec<usize>) -> NodeId {
        let graph = &mut self.graph;
        let op = Op::Matmul(false, false);
        let left = graph.shape(a).clone();
        if graph.shape(b).len() > 2 || left.len() == 2 {
            return graph.add(op, vec![a, b], shape);
        }
        let inner = left[left.len() - 1];
        let columns = shape[shape.len() - 1];
        let rows = left[..left.len() - 1].iter().product();
        let flat = graph.reshape(a, vec![rows, inner]);
        let product = graph.add(op, vec![flat, b], vec![rows, columns]);
        graph.reshape(product, shape)
    }

    fn softmax(&mut self, x: NodeId, log: bool, axis: usize) -> NodeId {
        let graph = &mut self.graph;
        let rank = graph.shape(x).len();
        let op = Op::Softmax { log };
        if axis + 1 == rank {
            return graph.add(op, vec![x], graph.shape(x).clone());
        }
        let mut order = other_axes(rank, &[axis]);
        order.push(axis);
        let back = inverse(&order);
        let turned = graph.permute(x, order);
        let result = graph.add(op, vec![turned], graph.shape(turned).clone());
        graph.permute(result, back)
    }
}

/// The order that undoes a permutation.
pub fn inverse(order: &[usize]) -> Vec<usize> {
    let mut back = vec![0; order.len()];
    for (i, &axis) in order.iter().enumerate() {
        back[axis] = i;
    }
    back
}
