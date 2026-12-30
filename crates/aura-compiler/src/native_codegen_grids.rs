//! Version a pair of loops over an int64 grid. Trace one output cell,
//! unrolling any small constant loops inside it. The trace uses only
//! immutable inputs, checked integer expressions and one store. See
//! `bounds` for the argument that every intermediate fits and every
//! index is in the square. The runtime checks the premises once.
//!
//! Keep the entire original loop as the fallback. The guard has no
//! observable effects and a successful trace never calls out or traps.
//! As for scalar fills, the caller excludes task and debugger builds.

use super::*;
#[path = "native_codegen_grid_bounds.rs"]
mod bounds;
use bounds::Range;

type Id = usize;

#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
}

#[derive(Clone, Copy)]
enum Expr {
    Width,
    Row,
    Column,
    Literal(i64),
    Read(Id),
    Abs(Id),
    Binary(Op, Id, Id),
}

#[derive(Clone, Copy)]
struct Integer {
    id: Id,
    range: Range,
}

#[derive(Clone, Copy)]
enum Local {
    Int(Integer),
    Flag(bool),
    Unit,
}

impl Local {
    fn int(self) -> Option<Integer> {
        match self {
            Self::Int(v) => Some(v),
            _ => None,
        }
    }

    fn fits(self, ty: &Type) -> bool {
        match (self, ty) {
            (Self::Int(_), Type::Named(name, _)) => name == "int64",
            (Self::Flag(_), Type::Named(name, _)) => name == "bool",
            (Self::Unit, Type::Unit) => true,
            _ => false,
        }
    }
}

pub(super) struct Grid<'a> {
    src: &'a str,
    dst: &'a str,
    width: &'a str,
    cursor: &'a str,
    limit: &'a str,
    start: i64,
    inset: i64,
    expressions: Vec<Expr>,
    store: (Id, Id),
}

struct Trace<'a> {
    src: &'a str,
    dst: &'a str,
    expressions: Vec<Expr>,
    locals: HashMap<&'a str, Local>,
    types: HashMap<&'a str, &'a Type>,
    fixed: HashSet<&'a str>,
    store: Option<(Id, Id)>,
}

impl<'a> Trace<'a> {
    fn push(&mut self, expr: Expr, range: Range) -> Local {
        let id = self.expressions.len();
        self.expressions
            .push(range.constant().map(Expr::Literal).unwrap_or(expr));
        Local::Int(Integer { id, range })
    }

    fn operand(&mut self, arg: &Operand) -> Option<Integer> {
        match arg {
            Operand::Place(name) => self.locals.get(name.as_str())?.int(),
            Operand::Int(n) => {
                let n = i64::try_from(*n).ok()?;
                self.push(Expr::Literal(n), Range::literal(n)).int()
            }
            _ => None,
        }
    }

    fn binary(&mut self, op: Op, a: Integer, b: Integer) -> Option<Local> {
        let (x, y) = (a.range, b.range);
        let range = match op {
            Op::Add => x.add(y)?,
            Op::Sub => x.sub(y)?,
            Op::Mul => x.mul(y)?,
            Op::Div => x.div(y)?,
            Op::Min | Op::Max => x.clamp_pair(y, matches!(op, Op::Min))?,
        };
        Some(self.push(Expr::Binary(op, a.id, b.id), range))
    }

    fn eval(&mut self, value: &Rvalue) -> Option<Local> {
        match value {
            Rvalue::Use(arg) => Some(Local::Int(self.operand(arg)?)),
            Rvalue::Unary {
                op: UnaryOp::Neg,
                value,
                ..
            } => {
                let zero = self.operand(&Operand::Int(0))?;
                let input = self.operand(value)?;
                self.binary(Op::Sub, zero, input)
            }
            Rvalue::Binary {
                op, left, right, ..
            } => {
                let a = self.operand(left)?;
                let b = self.operand(right)?;
                let op = match op {
                    BinaryOp::Add => Op::Add,
                    BinaryOp::Sub => Op::Sub,
                    BinaryOp::Mul => Op::Mul,
                    BinaryOp::FloorDiv => Op::Div,
                    BinaryOp::Less => {
                        return Some(Local::Flag(a.range.constant()? < b.range.constant()?))
                    }
                    _ => return None,
                };
                self.binary(op, a, b)
            }
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op,
                        receiver,
                        receiver_place,
                    },
                args,
                ..
            } if args.iter().all(|a| a.writeback_place.is_none()) => {
                let first = self.operand(&args.first()?.value)?;
                match (op, receiver, receiver_place) {
                    (RuntimeOp::Function(FunctionOp::Abs), None, None) if args.len() == 1 => {
                        Some(self.push(Expr::Abs(first.id), first.range.abs()?))
                    }
                    (RuntimeOp::Function(f @ (FunctionOp::Min | FunctionOp::Max)), None, None)
                        if args.len() == 2 =>
                    {
                        let op = if matches!(f, FunctionOp::Min) {
                            Op::Min
                        } else {
                            Op::Max
                        };
                        let second = self.operand(&args[1].value)?;
                        self.binary(op, first, second)
                    }
                    (RuntimeOp::List(op), Some(Operand::Place(list)), Some(root))
                        if list == root && first.range.is_index() =>
                    {
                        match op {
                            ListOp::IndexScalar(ScalarElement::Int64)
                            | ListOp::IndexScalarUnchecked(ScalarElement::Int64)
                                if list == self.src =>
                            {
                                Some(self.push(Expr::Read(first.id), Range::INPUT))
                            }
                            ListOp::SetIndexScalar(ScalarElement::Int64)
                                if list == self.dst && self.store.is_none() =>
                            {
                                let value = self.operand(&args.get(1)?.value)?;
                                self.store = Some((first.id, value.id));
                                Some(Local::Unit)
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn assign(&mut self, instruction: &'a Instruction) -> Option<()> {
        let Instruction::Assign { target, value } = instruction else {
            return None;
        };
        if self.fixed.contains(target.as_str()) || self.expressions.len() >= 768 {
            return None;
        }
        let result = self.eval(value)?;
        if !result.fits(self.types.get(target.as_str())?) {
            return None;
        }
        self.locals.insert(target, result);
        Some(())
    }

    /// Interpret any inner loops only when every branch resolves with
    /// constants. Include empty blocks in the work limit.
    fn cell(
        &mut self,
        inner: &fills::CountedLoop<'a>,
        blocks: &HashMap<&str, &'a BasicBlock>,
    ) -> Option<()> {
        let mut block = inner.body;
        let mut budget = 4096usize;
        while block.label != inner.header.label {
            budget = budget.checked_sub(1 + block.instructions.len())?;
            for instruction in &block.instructions {
                match instruction {
                    Instruction::Safepoint => {}
                    _ => self.assign(instruction)?,
                }
            }
            let next = match &block.terminator {
                Terminator::Goto(next) => next,
                Terminator::Branch {
                    condition: Operand::Place(flag),
                    then_label,
                    else_label,
                } => {
                    let Local::Flag(taken) = self.locals.get(flag.as_str())? else {
                        return None;
                    };
                    if *taken {
                        then_label
                    } else {
                        else_label
                    }
                }
                _ => return None,
            };
            block = *blocks.get(next.as_str())?;
        }
        Some(())
    }
}

fn list(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "list"
        && matches!(args.as_slice(), [Type::Named(kind, _)] if kind == "int64"))
}

fn exit<'a>(
    range: &fills::CountedLoop<'a>,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<&'a BasicBlock> {
    let Terminator::Branch { else_label, .. } = &range.header.terminator else {
        return None;
    };
    let end = *blocks.get(else_label.as_str())?;
    end.instructions.is_empty().then_some(end)
}

pub(super) fn plan(function: &MirFunction) -> Option<Grid<'_>> {
    if function.receiver.is_some()
        || function.params.len() != 2
        || !list(&function.return_type)
        || function
            .params
            .iter()
            .any(|p| p.passing != MirReceiverKind::Borrow)
    {
        return None;
    }
    let src = function.params.iter().find(|p| list(&p.ty))?.name.as_str();
    let width = function
        .params
        .iter()
        .find(|p| p.ty == Type::named("int64"))?
        .name
        .as_str();
    let blocks = function
        .blocks
        .iter()
        .map(|b| (b.label.as_str(), b))
        .collect::<HashMap<_, _>>();
    let entry = *blocks.get(function.entry.as_str())?;
    let outer = fills::range_head(entry, &blocks)?;
    let inner = fills::range_head(outer.body, &blocks)?;
    let Terminator::Return(Operand::MovePlace(dst)) = &exit(&outer, &blocks)?.terminator else {
        return None;
    };
    let back = fills::next(exit(&inner, &blocks)?, &blocks)?;
    if !matches!(&back.instructions[..], [Instruction::Safepoint])
        || fills::next(back, &blocks)?.label != outer.header.label
        || dst == src
    {
        return None;
    }
    let mut trace = Trace {
        src,
        dst,
        expressions: Vec::new(),
        locals: HashMap::new(),
        types: function
            .local_types
            .iter()
            .map(|l| (l.name.as_str(), &l.ty))
            .collect(),
        fixed: HashSet::from([src, width, dst.as_str()]),
        store: None,
    };
    if !list(trace.types.get(dst.as_str())?) {
        return None;
    }
    let mut control = HashSet::new();
    for r in [&outer, &inner] {
        for name in [r.cursor, r.limit, r.flag, r.binding] {
            if !name.starts_with("%t")
                || !control.insert(name)
                || !trace.types.get(name).is_some_and(|ty| {
                    matches!(ty, Type::Named(kind, _)
                    if kind == if name == r.flag { "bool" } else { "int64" })
                })
            {
                return None;
            }
        }
    }
    // Determine the column interval from its setup. No calls, list
    // accesses or outside locals participate. Row bounds are checked
    // against this same interval at run time.
    let n = trace.push(Expr::Width, Range::WIDTH);
    trace.locals.insert(width, n);
    for instruction in &outer.body.instructions {
        let Instruction::Assign { target, value } = instruction else {
            return None;
        };
        if matches!(value, Rvalue::Call { .. })
            || (control.contains(target.as_str())
                && target != inner.cursor
                && target != inner.limit)
        {
            return None;
        }
        trace.assign(instruction)?;
    }
    let start = trace.locals.get(inner.cursor)?.int()?.range.constant()?;
    let inset = trace.locals.get(inner.limit)?.int()?.range.inset()?;
    let axis = Range::axis(start, inset)?;
    // The only live-ins for each cell are its coordinates, the width
    // and the input list. A reference to a carried accumulator fails.
    trace.locals.clear();
    trace.fixed.extend(control);
    let row = trace.push(Expr::Row, axis);
    let col = trace.push(Expr::Column, axis);
    trace
        .locals
        .extend([(width, n), (outer.binding, row), (inner.binding, col)]);
    trace.cell(&inner, &blocks)?;
    Some(Grid {
        src,
        dst,
        width,
        cursor: outer.cursor,
        limit: outer.limit,
        start,
        inset,
        expressions: trace.expressions,
        store: trace.store?,
    })
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_int64_grid(&mut self, grid: Grid<'_>) -> Result<(), String> {
        for name in [grid.src, grid.dst, grid.width, grid.cursor, grid.limit] {
            if self.view_places.contains_key(name)
                || !self.variables.contains_key(name)
                || self.snapshot_of_root(name).is_some()
            {
                return Ok(());
            }
        }
        let input = self.load_place(grid.src)?.values[0];
        let output = self.load_place(grid.dst)?.values[0];
        let width = self.load_place(grid.width)?.values[0];
        let cursor = self.load_place(grid.cursor)?.values[0];
        let limit = self.load_place(grid.limit)?.values[0];
        let check = self.builder.create_block();
        let ready = self.builder.create_block();
        let rows = self.builder.create_block();
        let row = self.builder.append_block_param(rows, types::I64);
        let cells = self.builder.create_block();
        let col = self.builder.append_block_param(cells, types::I64);
        let next_row = self.builder.create_block();
        let done = self.builder.create_block();
        let resume = self.builder.append_block_param(done, types::I64);

        let first = self.builder.icmp_imm(IntCC::Equal, cursor, grid.start);
        let end = self.builder.iadd_imm(width, -grid.inset);
        let last = self.builder.icmp(IntCC::Equal, limit, end);
        let same = self.builder.band(first, last);
        self.builder.brif(same, check, &[], done, &[cursor]);
        self.builder.switch_to_block(check);
        self.builder.seal_block(check);
        let valid = self.runtime_call_results(
            self.runtime[RuntimeFn::VecInt64Grid],
            &[input, output, width],
        )[0];
        self.builder.brif(valid, ready, &[], done, &[cursor]);

        // The guard establishes contiguous, nonoverlapping int64 storage,
        // n >= 3, at least one row and column, and a bound on each read.
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        let src = self.list_view_word(input, list_snapshots::ViewWord::Elements);
        let dst = self.list_view_word(output, list_snapshots::ViewWord::Elements);
        let start = self.builder.iconst(types::I64, grid.start);
        self.builder.jump(rows, &[start]);
        self.builder.switch_to_block(rows);
        self.builder.jump(cells, &[start]);
        self.builder.switch_to_block(cells);
        let flags = MemFlags::trusted_in(AliasClass::ListElements);
        let mut values = Vec::with_capacity(grid.expressions.len());
        for expr in grid.expressions {
            let cell = match expr {
                Expr::Width => width,
                Expr::Row => row,
                Expr::Column => col,
                Expr::Literal(value) => self.builder.iconst(types::I64, value),
                Expr::Read(id) => {
                    let addr = self.scalar_list_element(src, values[id], 8);
                    self.builder.load(types::I64, flags, addr, 0)
                }
                Expr::Abs(id) => {
                    let value = values[id];
                    let neg = self.builder.ineg(value);
                    let below = self.builder.icmp_imm(IntCC::SignedLessThan, value, 0);
                    self.builder.select(below, neg, value)
                }
                Expr::Binary(op, a, b) => {
                    let (a, b) = (values[a], values[b]);
                    match op {
                        Op::Add => self.builder.iadd(a, b),
                        Op::Sub => self.builder.isub(a, b),
                        Op::Mul => self.builder.imul(a, b),
                        Op::Div => self.builder.udiv(a, b),
                        Op::Min | Op::Max => {
                            let less = self.builder.icmp(IntCC::SignedLessThan, a, b);
                            if matches!(op, Op::Min) {
                                self.builder.select(less, a, b)
                            } else {
                                self.builder.select(less, b, a)
                            }
                        }
                    }
                }
            };
            values.push(cell);
        }
        let (index, value) = grid.store;
        let addr = self.scalar_list_element(dst, values[index], 8);
        self.builder.store(flags, values[value], addr, 0);
        let next = self.builder.iadd_imm(col, 1);
        let more = self.builder.icmp(IntCC::SignedLessThan, next, limit);
        self.builder.brif(more, cells, &[next], next_row, &[]);
        self.builder.seal_block(cells);
        self.builder.switch_to_block(next_row);
        self.builder.seal_block(next_row);
        let next = self.builder.iadd_imm(row, 1);
        let more = self.builder.icmp(IntCC::SignedLessThan, next, limit);
        self.builder.brif(more, rows, &[next], done, &[limit]);
        self.builder.seal_block(rows);

        // On success the original outer loop sees an exhausted range.
        // A miss leaves the initial cursor and every user value intact.
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.store_place(
            grid.cursor,
            ValueRef {
                values: vec![resume],
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )
    }
}
