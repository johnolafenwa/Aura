//! Turns a function into a graph: calls are inlined and loops unrolled.

use crate::check::matching;
use crate::elements::{Binary, Unary};
use crate::fault::{fail, Checked};
use crate::graph::{build_list, Graph, NodeId, Op, Output, Reduction, Window, NONE};
use crate::lists::ListId;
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
        graph: Graph {
            function: function.tree.name.text.clone(),
            ..Graph::default()
        },
    };
    let mut frame = Frame::new(function);
    for (slot, (name, ty)) in function.values[..function.parameters].iter().enumerate() {
        let shape = lowering.shape(ty);
        let graph = &mut lowering.graph;
        graph.parameters.push(name.clone());
        let node = graph.add(Op::Input(slot as u32), NONE, NONE, shape);
        frame.slots[slot] = Meaning::Node(node);
    }
    let node = lowering.body(function, frame)?;
    let mut graph = lowering.graph;
    graph.outputs.push(Output {
        gradient_of: None,
        node,
    });
    Ok(graph)
}

/// The id of a list of axes.
fn list(graph: &mut Graph, axes: impl IntoIterator<Item = usize>) -> ListId {
    let axes: Vec<u32> = axes.into_iter().map(|axis| axis as u32).collect();
    graph.lists.id(&axes)
}

impl Lowering<'_> {
    fn shape(&mut self, ty: &[Dim]) -> ListId {
        let program = self.program;
        list(&mut self.graph, ty.iter().map(|&dim| program.size(dim)))
    }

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
            Some(order) => {
                let order = list(&mut self.graph, order);
                self.graph.permute(node, order)
            }
            None => node,
        };
        if from.len() < to.len() {
            let keep = list(&mut self.graph, keep);
            let shape = self.shape(to);
            self.graph.broadcast(node, keep, shape)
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
            let axes = list(&mut self.graph, axes.iter().copied());
            self.graph.reduce(reduction, x, axes)
        }
    }

    fn expression(&mut self, expr: &Expr, frame: &Frame) -> Checked<NodeId> {
        let node = match &expr.kind {
            ExprKind::Number(value) => {
                let shape = self.shape(&[]);
                self.graph.constant(*value, shape)
            }
            ExprKind::Loop(slot) => {
                let shape = self.shape(&[]);
                self.graph.constant(frame.step(*slot) as f32, shape)
            }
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
                self.matmul(a, b, &expr.ty)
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
                let shape = self.shape(&expr.ty);
                let op = Op::Pick {
                    axis: *axis as u32,
                    at: part as u32,
                };
                self.graph.add(op, x, NONE, shape)
            }
            ExprKind::Reduce(reduction, value, axes) => {
                let x = self.expression(value, frame)?;
                self.reduced(*reduction, x, axes)
            }
            ExprKind::Mean(value, axes) => {
                let x = self.expression(value, frame)?;
                let count: usize = axes
                    .iter()
                    .map(|&axis| self.graph.shape(x)[axis] as usize)
                    .product();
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
                let order = list(&mut self.graph, order.iter().copied());
                self.graph.permute(x, order)
            }
            ExprKind::Reshape(value) => {
                let x = self.expression(value, frame)?;
                let shape = self.shape(&expr.ty);
                self.graph.reshape(x, shape)
            }
            ExprKind::Rename(value) => self.expression(value, frame)?,
            ExprKind::Expand(value) => {
                let x = self.expression(value, frame)?;
                self.matched(x, &value.ty, &expr.ty)
            }
            ExprKind::Index => {
                let shape = self.shape(&expr.ty);
                self.graph.add(Op::Index, NONE, NONE, shape)
            }
            ExprKind::OneHot(value) => {
                let x = self.expression(value, frame)?;
                let shape = self.shape(&expr.ty);
                let last = expr.ty.len() - 1;
                let size = self.shape(&expr.ty[last..]);
                let graph = &mut self.graph;
                let front = list(graph, 0..last);
                let wide = graph.broadcast(x, front, shape);
                let index = graph.add(Op::Index, NONE, NONE, size);
                let back = list(graph, [last]);
                let index = graph.broadcast(index, back, shape);
                graph.binary(Binary::Equal, wide, index)
            }
            ExprKind::Gather(table, positions) => {
                let table = self.expression(table, frame)?;
                let positions = self.expression(positions, frame)?;
                let shape = self.shape(&expr.ty);
                self.graph.add(Op::Gather, table, positions, shape)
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
                    stride: *stride as u32,
                    pad: *pad as u32,
                };
                let shape = self.shape(&expr.ty);
                self.graph.add(Op::Conv(window), images, filters, shape)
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

    fn matmul(&mut self, a: NodeId, b: NodeId, ty: &[Dim]) -> NodeId {
        let shape = self.shape(ty);
        let graph = &mut self.graph;
        let op = Op::Matmul(false, false);
        let left = graph.shape(a);
        if graph.shape(b).len() > 2 || left.len() == 2 {
            return graph.add(op, a, b, shape);
        }
        let inner = left[left.len() - 1];
        let rows = left[..left.len() - 1].iter().product();
        let columns = self.program.size(ty[ty.len() - 1]) as u32;
        let flat_shape = graph.lists.id(&[rows, inner]);
        let product_shape = graph.lists.id(&[rows, columns]);
        let flat = graph.reshape(a, flat_shape);
        let product = graph.add(op, flat, b, product_shape);
        graph.reshape(product, shape)
    }

    fn softmax(&mut self, x: NodeId, log: bool, axis: usize) -> NodeId {
        let graph = &mut self.graph;
        let rank = graph.shape(x).len();
        let op = Op::Softmax { log };
        if axis + 1 == rank {
            return graph.add(op, x, NONE, graph.shape_id(x));
        }
        let order = list(
            graph,
            (0..rank).filter(|&other| other != axis).chain([axis]),
        );
        let back = inverse(graph, order);
        let turned = graph.permute(x, order);
        let result = graph.add(op, turned, NONE, graph.shape_id(turned));
        graph.permute(result, back)
    }
}

/// The order that undoes a permutation.
pub fn inverse(graph: &mut Graph, order: ListId) -> ListId {
    build_list(&mut graph.lists, |lists, new| {
        let order = lists.get(order);
        new.resize(order.len(), 0);
        for (i, &axis) in (0..).zip(order) {
            new[axis as usize] = i;
        }
    })
}
