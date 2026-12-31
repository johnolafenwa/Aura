//! Keep a small set of float64 list elements in registers across repeated
//! calls. For `for _ in range(n): step(xs, ys, dt)`, trace a single call
//! through MIR. Only constant integer control, fixed indices, and strict
//! floating-point arithmetic are eligible. Any unresolved check, other
//! effect, or exceeded budget leaves the original program alone.
//!
//! At loop entry, check every list's representation, length, write
//! permission and disjointness. The trace can then run without calls or
//! traps. An element read sees the last write to that slot, including
//! writes in the same step. Only the final values go back to memory.
//! The original loop remains the fallback with all its error locations.
//! Like scalar fills, this requires a serial program with no debugger.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

type Id = usize;
type Slot = (usize, i32);

#[derive(Clone, Copy)]
enum Local {
    Integer(i64),
    Flag(bool),
    Float(Id),
    Unit,
}

impl Local {
    fn float(self) -> Option<Id> {
        if let Self::Float(id) = self {
            Some(id)
        } else {
            None
        }
    }

    fn fits(self, ty: &Type) -> bool {
        match (self, ty) {
            (Self::Integer(_), Type::Named(name, _)) => name == "int64",
            (Self::Float(_), Type::Named(name, _)) => name == "float64",
            (Self::Flag(_), Type::Named(name, _)) => name == "bool",
            (Self::Unit, Type::Unit) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
enum Expr {
    Literal(f64),
    Parameter(usize),
    Read(Slot),
    Binary(BinaryOp, Id, Id),
    Sqrt(Id),
}

#[derive(Default)]
struct Trace {
    expressions: Vec<Expr>,
    // A slot is a list parameter and a byte offset. Ordered maps keep
    // the block arguments deterministic across builds.
    initial: BTreeSet<Slot>,
    written: BTreeMap<Slot, Id>,
}

impl Trace {
    fn push(&mut self, expr: Expr) -> Local {
        let id = self.expressions.len();
        self.expressions.push(expr);
        Local::Float(id)
    }

    fn operand(&mut self, arg: &Operand, locals: &HashMap<&str, Local>) -> Option<Local> {
        match arg {
            Operand::Place(name) => locals.get(name.as_str()).copied(),
            Operand::Int(n) => Some(Local::Integer(i64::try_from(*n).ok()?)),
            Operand::Float(f) => Some(self.push(Expr::Literal(*f))),
            _ => None,
        }
    }

    fn assign(
        &mut self,
        value: &Rvalue,
        locals: &HashMap<&str, Local>,
        function: &MirFunction,
    ) -> Option<Local> {
        match value {
            Rvalue::Use(arg) => self.operand(arg, locals),
            Rvalue::Binary {
                op,
                left,
                right,
                trap,
                ..
            } => {
                let a = self.operand(left, locals)?;
                let b = self.operand(right, locals)?;
                match (a, b) {
                    // Even if the ordinary loop carries overflow checks,
                    // every integer operation here must fit in int64.
                    (Local::Integer(a), Local::Integer(b)) => match op {
                        BinaryOp::Add => Some(Local::Integer(a.checked_add(b)?)),
                        BinaryOp::Sub => Some(Local::Integer(a.checked_sub(b)?)),
                        BinaryOp::Mul => Some(Local::Integer(a.checked_mul(b)?)),
                        BinaryOp::Less => Some(Local::Flag(a < b)),
                        _ => None,
                    },
                    (Local::Float(a), Local::Float(b))
                        if matches!(trap, ArithmeticTrap::None)
                            && matches!(
                                op,
                                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
                            ) =>
                    {
                        Some(self.push(Expr::Binary(*op, a, b)))
                    }
                    _ => None,
                }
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
                if matches!(op, RuntimeOp::Function(FunctionOp::Sqrt)) {
                    let [arg] = args.as_slice() else { return None };
                    let input = self.operand(&arg.value, locals)?.float()?;
                    return Some(self.push(Expr::Sqrt(input)));
                }
                let (Some(Operand::Place(place)), Some(root)) = (receiver, receiver_place) else {
                    return None;
                };
                if place != root {
                    return None;
                }
                let list = function.params.iter().position(|p| p.name == *place)?;
                let Local::Integer(index) = self.operand(&args.first()?.value, locals)? else {
                    return None;
                };
                // Negative indices depend on the actual length. The
                // displacement and the end of its window must fit in i32.
                if !(0..i64::from(i32::MAX / 8)).contains(&index) {
                    return None;
                }
                let slot = (list, index as i32 * 8);
                match op {
                    RuntimeOp::List(ListOp::IndexScalar(ScalarElement::Float64)) => {
                        if let Some(&id) = self.written.get(&slot) {
                            return Some(Local::Float(id));
                        }
                        self.initial.insert(slot);
                        Some(self.push(Expr::Read(slot)))
                    }
                    RuntimeOp::List(ListOp::SetIndexScalar(ScalarElement::Float64))
                        if function.params[list].passing == MirReceiverKind::BorrowMut =>
                    {
                        let id = self.operand(&args.get(1)?.value, locals)?.float()?;
                        self.written.insert(slot, id);
                        Some(Local::Unit)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn build(function: &MirFunction) -> Option<Self> {
        if function.receiver.is_some()
            || function.return_type != Type::Unit
            || function.params.len() > 16
        {
            return None;
        }
        let mut trace = Trace::default();
        let mut locals = HashMap::new();
        for (i, param) in function.params.iter().enumerate() {
            if param.ty == Type::named("float64") && param.passing == MirReceiverKind::Borrow {
                locals.insert(param.name.as_str(), trace.push(Expr::Parameter(i)));
            } else if !float_list(&param.ty) || param.passing == MirReceiverKind::Value {
                return None;
            }
        }
        let types: HashMap<_, _> = function
            .local_types
            .iter()
            .map(|l| (l.name.as_str(), &l.ty))
            .collect();
        let blocks: HashMap<_, _> = function
            .blocks
            .iter()
            .map(|b| (b.label.as_str(), b))
            .collect();
        let mut label = function.entry.as_str();
        // Count terminators too. A loop of empty blocks cannot stall
        // compilation, and a large static trip count cannot inflate code.
        let mut budget = 4096usize;
        loop {
            let block = *blocks.get(label)?;
            budget = budget.checked_sub(1 + block.instructions.len())?;
            for instruction in &block.instructions {
                match instruction {
                    Instruction::Assign { target, value } => {
                        let value = trace.assign(value, &locals, function)?;
                        if !value.fits(types.get(target.as_str())?)
                            || trace.expressions.len() > 768
                            || trace.initial.len() + trace.written.len() > 128
                        {
                            return None;
                        }
                        locals.insert(target.as_str(), value);
                    }
                    Instruction::Safepoint => {}
                    Instruction::Eval {
                        value: Operand::Place(name),
                    } if matches!(locals.get(name.as_str()), Some(Local::Unit)) => {}
                    _ => return None,
                }
            }
            label = match &block.terminator {
                Terminator::Goto(next) => next,
                Terminator::Branch {
                    condition,
                    then_label,
                    else_label,
                } => {
                    let Local::Flag(taken) = trace.operand(condition, &locals)? else {
                        return None;
                    };
                    if taken {
                        then_label
                    } else {
                        else_label
                    }
                }
                Terminator::Return(Operand::Unit) if !trace.written.is_empty() => {
                    return Some(trace)
                }
                _ => return None,
            };
        }
    }
}

fn float_list(ty: &Type) -> bool {
    matches!(ty, Type::Named(list, types) if list == "list"
        && matches!(types.as_slice(), [Type::Named(element, _)] if element == "float64"))
}

pub(super) struct Steps<'a> {
    cursor: &'a str,
    limit: &'a str,
    args: &'a [MirArg],
    trace: Trace,
}

pub(super) fn plans<'a>(
    module: &MirModule,
    caller: &'a MirFunction,
) -> HashMap<&'a str, Steps<'a>> {
    let blocks = caller
        .blocks
        .iter()
        .map(|b| (b.label.as_str(), b))
        .collect();
    let mut result = HashMap::new();
    for entry in &caller.blocks {
        let Some(range) = fills::counted_loop(entry, &blocks) else {
            continue;
        };
        if let Some(steps) = plan(module, caller, range) {
            result.insert(entry.label.as_str(), steps);
        }
    }
    result
}

fn plan<'a>(
    module: &MirModule,
    caller: &'a MirFunction,
    range: fills::CountedLoop<'a>,
) -> Option<Steps<'a>> {
    let [Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee: CallTarget::Name(name),
                args,
                type_args,
            },
    }, Instruction::Eval {
        value: Operand::Place(discarded),
    }] = range.body.instructions.as_slice()
    else {
        return None;
    };
    if target != discarded || !type_args.is_empty() {
        return None;
    }
    let temps = [
        range.cursor,
        range.limit,
        range.binding,
        range.flag,
        target.as_str(),
    ];
    for (i, name) in temps.iter().enumerate() {
        if !name.starts_with("%t") || temps[..i].contains(name) {
            return None;
        }
    }
    let callee = module.functions.iter().find(|f| f.name == *name)?;
    if args.len() != callee.params.len() {
        return None;
    }
    let ty = |place: &str| {
        caller
            .local_types
            .iter()
            .find(|l| l.name == place)
            .map(|l| &l.ty)
    };
    let int = Type::named("int64");
    for local in [range.cursor, range.limit, range.binding] {
        if ty(local)? != &int {
            return None;
        }
    }
    for (arg, param) in args.iter().zip(&callee.params) {
        if arg.name.is_some() {
            return None;
        }
        match &arg.value {
            Operand::Place(place)
                if !place.starts_with('%') && !place.contains('.') && ty(place)? == &param.ty =>
            {
                let mutable = param.passing == MirReceiverKind::BorrowMut;
                if arg.writeback_place.as_ref() != mutable.then_some(place) {
                    return None;
                }
            }
            Operand::Float(_)
                if param.ty == Type::named("float64") && arg.writeback_place.is_none() => {}
            _ => return None,
        }
    }
    // The result, induction binding and test are private to this range.
    // No source local changes on an accelerated iteration except the lists.
    let mut mentions = Vec::new();
    for block in &caller.blocks {
        if [range.header, range.step, range.body]
            .iter()
            .any(|b| b.label == block.label)
        {
            continue;
        }
        mentions.clear();
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut mentions);
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
        if mentions.iter().any(|name| temps[2..].contains(name)) {
            return None;
        }
    }
    Some(Steps {
        cursor: range.cursor,
        limit: range.limit,
        args,
        trace: Trace::build(callee)?,
    })
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_float_steps(&mut self, steps: Steps<'_>) -> Result<(), String> {
        for arg in steps.args {
            if let Operand::Place(place) = &arg.value {
                if self.view_places.contains_key(place)
                    || !self.variables.contains_key(place)
                    || self.snapshot_of_root(place).is_some()
                {
                    return Ok(());
                }
            }
        }
        let trace = steps.trace;
        let args = steps
            .args
            .iter()
            .map(|arg| match &arg.value {
                Operand::Float(f) => Ok(self.builder.f64const(*f)),
                Operand::Place(name) => Ok(self.load_place(name)?.values[0]),
                _ => unreachable!("validated step argument"),
            })
            .collect::<Result<Vec<_>, String>>()?;
        let end = self.load_place(steps.limit)?.values[0];
        let start = self.builder.iconst(types::I64, 0);
        let ready = self.builder.create_block();
        let done = self.builder.create_block();
        let resume = self.builder.append_block_param(done, types::I64);
        let positive = self.builder.icmp_imm(IntCC::SignedGreaterThan, end, 0);
        self.builder.brif(positive, ready, &[], done, &[start]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);

        let mut windows = BTreeMap::<usize, (i32, bool)>::new();
        for &(list, offset) in trace.initial.iter().chain(trace.written.keys()) {
            let (bytes, write) = windows.entry(list).or_default();
            *bytes = (*bytes).max(offset + 8);
            *write |= trace.written.contains_key(&(list, offset));
        }
        let mut valid = positive;
        let mut data = BTreeMap::new();
        for (&list, &(bytes, write)) in &windows {
            let length = self.builder.iconst(types::I64, i64::from(bytes / 8));
            let writable = self.builder.iconst(types::I64, i64::from(write));
            let address = self.runtime_call_results(
                self.runtime[RuntimeFn::VecFloat64Window],
                &[args[list], length, writable],
            )[0];
            let present = self.builder.icmp_imm(IntCC::NotEqual, address, 0);
            valid = self.builder.band(valid, present);
            // Both unsigned distances cover the opposite window exactly
            // when the ranges do not overlap. The live storage of a list
            // never wraps the address space. Read-only ranges may overlap.
            for (&other, &base) in &data {
                let (size, changed) = windows[&other];
                if write || changed {
                    let distance = self.builder.isub(address, base);
                    let after = self.builder.icmp_imm(
                        IntCC::UnsignedGreaterThanOrEqual,
                        distance,
                        i64::from(size),
                    );
                    let distance = self.builder.isub(base, address);
                    let before = self.builder.icmp_imm(
                        IntCC::UnsignedGreaterThanOrEqual,
                        distance,
                        i64::from(bytes),
                    );
                    let apart = self.builder.band(after, before);
                    valid = self.builder.band(valid, apart);
                }
            }
            data.insert(list, address);
        }

        let load = self.builder.create_block();
        let body = self.builder.create_block();
        let store = self.builder.create_block();
        self.builder.brif(valid, load, &[], done, &[start]);
        self.builder.switch_to_block(load);
        self.builder.seal_block(load);
        let flags = MemFlags::trusted_in(AliasClass::ListElements);
        let index = self.builder.append_block_param(body, types::I64);
        let mut initial = vec![start];
        let mut carried = Vec::new();
        let mut inputs = BTreeMap::new();
        for &slot @ (list, offset) in &trace.initial {
            let value = self.builder.load(types::F64, flags, data[&list], offset);
            if let Some(&id) = trace.written.get(&slot) {
                initial.push(value);
                carried.push(id);
                inputs.insert(slot, self.builder.append_block_param(body, types::F64));
            } else {
                inputs.insert(slot, value);
            }
        }
        self.builder.jump(body, &initial);
        self.builder.switch_to_block(body);
        let mut values = Vec::with_capacity(trace.expressions.len());
        for expr in trace.expressions {
            let value = match expr {
                Expr::Read(slot) => inputs[&slot],
                Expr::Literal(f) => self.builder.f64const(f),
                Expr::Parameter(i) => args[i],
                Expr::Sqrt(a) => self.builder.fsqrt(values[a]),
                Expr::Binary(op, a, b) => match op {
                    BinaryOp::Add => self.builder.fadd(values[a], values[b]),
                    BinaryOp::Sub => self.builder.fsub(values[a], values[b]),
                    BinaryOp::Mul => self.builder.fmul(values[a], values[b]),
                    BinaryOp::Div => self.builder.fdiv(values[a], values[b]),
                    _ => unreachable!("only nontrapping floating-point arithmetic"),
                },
            };
            values.push(value);
        }
        let next = self.builder.iadd_imm(index, 1);
        let more = self.builder.icmp(IntCC::SignedLessThan, next, end);
        let mut updated = vec![next];
        updated.extend(carried.iter().map(|&id| values[id]));
        self.builder.brif(more, body, &updated, store, &[]);
        self.builder.seal_block(body);
        self.builder.switch_to_block(store);
        self.builder.seal_block(store);
        for ((list, offset), id) in trace.written {
            self.builder.store(flags, values[id], data[&list], offset);
        }
        self.builder.jump(done, &[end]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.store_place(
            steps.cursor,
            ValueRef {
                values: vec![resume],
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )
    }
}
