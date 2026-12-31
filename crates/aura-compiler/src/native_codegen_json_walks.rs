//! A read-only preorder fold over a parsed JSON value. The tape already
//! stores values in exactly the order of a visit that updates a plain
//! record, then visits each child once. Skip the object keys and run the
//! scalar updates on the node words. No payload boxes or recursion.
//!
//! The fold only changes local words. If any update might fail, discard
//! them all and run the ordinary function from its original arguments.
//! This keeps the exact trap, source position and recursive call stack.

use super::*;
use aura_runtime::json_tape;

type Id = usize;

#[derive(Clone, Copy)]
enum Step {
    Field(usize),
    Int(i64),
    Float(f64),
    IntegerPayload,
    FloatPayload,
    ByteLen,
    Binary(BinaryOp, Id, Id),
    Round(Id),
}

struct Update {
    steps: Vec<(ScalarKind, Step)>,
    result: Vec<Id>,
}

pub(super) struct Walk<'a> {
    arms: Vec<((i64, i64), Update)>,
    exit: &'a str,
}

fn assign(instruction: &Instruction) -> Option<(&str, &Rvalue)> {
    match instruction {
        Instruction::Assign { target, value } => Some((target, value)),
        _ => None,
    }
}

fn go(block: &BasicBlock) -> Option<&str> {
    match &block.terminator {
        Terminator::Goto(next) => Some(next),
        _ => None,
    }
}

fn branch<'a>(block: &'a BasicBlock, test: &str) -> Option<(&'a str, &'a str)> {
    match &block.terminator {
        Terminator::Branch {
            condition: Operand::Place(condition),
            then_label,
            else_label,
        } if condition == test => Some((then_label, else_label)),
        _ => None,
    }
}

fn call<'a>(
    instruction: &'a Instruction,
    expected: RuntimeOp,
    source: &str,
) -> Option<(&'a str, &'a [MirArg])> {
    let (
        target,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op,
                    receiver: Some(Operand::Place(place)),
                    receiver_place: Some(receiver),
                },
            args,
            type_args,
        },
    ) = assign(instruction)?
    else {
        return None;
    };
    (*op == expected
        && place == source
        && receiver == source
        && type_args.is_empty()
        && args
            .iter()
            .all(|a| a.name.is_none() && a.writeback_place.is_none()))
    .then_some((target, args))
}

struct Visitor<'a> {
    function: &'a MirFunction,
    blocks: HashMap<&'a str, &'a BasicBlock>,
    node: &'a str,
    state: &'a str,
}

impl<'a> Visitor<'a> {
    fn block(&self, label: &str) -> Option<&'a BasicBlock> {
        self.blocks.get(label).copied()
    }

    fn recursive_call(
        &self,
        instruction: &Instruction,
        eval: &Instruction,
        child: &str,
    ) -> Option<()> {
        let (
            temp,
            Rvalue::Call {
                callee: CallTarget::Name(name),
                args,
                type_args,
            },
        ) = assign(instruction)?
        else {
            return None;
        };
        let [node, state] = args.as_slice() else {
            return None;
        };
        (name == &self.function.name
            && type_args.is_empty()
            && node.name.is_none()
            && state.name.is_none()
            && node.writeback_place.is_none()
            && matches!(&node.value, Operand::Place(p) if p == child)
            && matches!(&state.value, Operand::Place(p) if p == self.state)
            && state.writeback_place.as_deref() == Some(self.state)
            && matches!(eval, Instruction::Eval { value: Operand::Place(p) } if p == temp))
        .then_some(())
    }

    /// The key comes from this same, unmodified dictionary. A lookup
    /// lends its value only to the recursive call. Neither branch can
    /// do anything else with the entry or the key.
    fn object_child(&self, body: &'a BasicBlock, dict: &str, key: &str) -> Option<&'a str> {
        let [contains] = body.instructions.as_slice() else {
            return None;
        };
        let (test, [arg]) = call(contains, RuntimeOp::Dict(DictOp::ContainsKey), dict)? else {
            return None;
        };
        if !matches!(&arg.value, Operand::Place(p) if p == key) {
            return None;
        }
        let (found, missing) = branch(body, test)?;
        let (found, missing) = (self.block(found)?, self.block(missing)?);
        let [Instruction::BeginElementLoan {
            loan,
            source,
            selector: Operand::Place(selector),
            projection,
            mutable: false,
            ..
        }, visit, eval, Instruction::EndLoan { loan: end }, Instruction::Release { place }] =
            found.instructions.as_slice()
        else {
            return None;
        };
        if source != dict
            || selector != key
            || !projection.is_empty()
            || loan != end
            || place != key
            || !matches!(missing.instructions.as_slice(), [Instruction::Release { place }] if place == key)
            || go(found)? != go(missing)?
        {
            return None;
        }
        self.recursive_call(visit, eval, loan)?;
        let join = self.block(go(found)?)?;
        if !join.instructions.is_empty() {
            return None;
        }
        go(join)
    }

    /// Split off the exact for-each loop. Check its setup, loop test,
    /// advancing fetch, body, backedge and exit. Only the straight-line
    /// prefix can contribute updates to this container's visit.
    fn children(
        &self,
        arm: &'a BasicBlock,
        payload: &str,
        object: bool,
        exit: &str,
    ) -> Option<&'a [Instruction]> {
        let [prefix @ .., length, start] = arm.instructions.as_slice() else {
            return None;
        };
        let (prefix, list) = if object {
            let [updates @ .., keys] = prefix else {
                return None;
            };
            let (keys, []) = call(keys, RuntimeOp::Dict(DictOp::Keys), payload)? else {
                return None;
            };
            (updates, keys)
        } else {
            (prefix, payload)
        };
        let (limit, []) = call(length, RuntimeOp::List(ListOp::Len), list)? else {
            return None;
        };
        let (index, Rvalue::Use(Operand::Int(0))) = assign(start)? else {
            return None;
        };
        let header = self.block(go(arm)?)?;
        let [test] = header.instructions.as_slice() else {
            return None;
        };
        let (
            test,
            Rvalue::Binary {
                op: BinaryOp::Less,
                left: Operand::Place(i),
                right: Operand::Place(n),
                ..
            },
        ) = assign(test)?
        else {
            return None;
        };
        if i != index || n != limit || index == limit {
            return None;
        }
        let (fetch, done) = branch(header, test)?;
        let (fetch, done) = (self.block(fetch)?, self.block(done)?);
        let [Instruction::IndexInRange {
            list: checked,
            index: cursor,
        }, read, next] = fetch.instructions.as_slice()
        else {
            return None;
        };
        let (item, [at, _, _]) = call(read, RuntimeOp::List(ListOp::IndexUnchecked), list)? else {
            return None;
        };
        let (
            target,
            Rvalue::Binary {
                op: BinaryOp::Add,
                left: Operand::Place(prev),
                right: Operand::Int(1),
                ..
            },
        ) = assign(next)?
        else {
            return None;
        };
        if checked != list
            || cursor != index
            || target != index
            || prev != index
            || !matches!(&at.value, Operand::Place(p) if p == index)
            || go(done)? != exit
        {
            return None;
        }
        let body = self.block(go(fetch)?)?;
        let back = if object {
            if !matches!(done.instructions.as_slice(), [Instruction::Release { place: map }, Instruction::Release { place: keys }] if map == payload && keys == list)
            {
                return None;
            }
            self.object_child(body, payload, item)?
        } else {
            if !matches!(done.instructions.as_slice(), [Instruction::Release { place }] if place == list)
            {
                return None;
            }
            let [visit, Instruction::Release { place }, eval] = body.instructions.as_slice() else {
                return None;
            };
            if place != item {
                return None;
            }
            self.recursive_call(visit, eval, item)?;
            go(body)?
        };
        let back = self.block(back)?;
        (matches!(back.instructions.as_slice(), [Instruction::Safepoint])
            && go(back)? == header.label)
            .then_some(prefix)
    }
}

impl Update {
    fn push(&mut self, kind: ScalarKind, step: Step) -> Id {
        let id = self.steps.len();
        self.steps.push((kind, step));
        id
    }

    fn read(&mut self, vars: &HashMap<String, Id>, operand: &Operand) -> Option<Id> {
        match operand {
            Operand::Place(name) => vars.get(name).copied(),
            Operand::Int(v) => {
                Some(self.push(ScalarKind::Int64, Step::Int(i64::try_from(*v).ok()?)))
            }
            Operand::Float(v) => Some(self.push(ScalarKind::Float64, Step::Float(*v))),
            _ => None,
        }
    }

    /// Track every assignment in order, including earlier writes to a
    /// field read again in this arm. No opaque values escape the update.
    fn trace(
        visitor: &Visitor<'_>,
        fields: &[&str],
        variant: &str,
        payload: Option<&str>,
        code: &[Instruction],
    ) -> Option<Self> {
        use ScalarKind::{Float64, Int64};
        let mut result = Self {
            steps: Vec::new(),
            result: Vec::new(),
        };
        let names: Vec<_> = fields
            .iter()
            .map(|f| format!("{}.{f}", visitor.state))
            .collect();
        let mut vars = HashMap::new();
        for (index, place) in names.iter().enumerate() {
            vars.insert(place.clone(), result.push(Int64, Step::Field(index)));
        }
        let mut text = None;
        if let Some(p) = payload {
            match variant {
                "Int" => {
                    vars.insert(p.to_owned(), result.push(Int64, Step::IntegerPayload));
                }
                "Float" => {
                    vars.insert(p.to_owned(), result.push(Float64, Step::FloatPayload));
                }
                "String" => text = Some(p),
                "Array" | "Object" => (),
                _ => return None,
            }
        }
        for instruction in code {
            if let Instruction::Release { place } = instruction {
                if text.take() != Some(place.as_str()) {
                    return None;
                }
                continue;
            }
            let (target, value) = assign(instruction)?;
            let id = match value {
                Rvalue::Use(input) => result.read(&vars, input)?,
                Rvalue::Binary {
                    op: op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul),
                    left,
                    right,
                    ..
                } => {
                    let a = result.read(&vars, left)?;
                    let b = result.read(&vars, right)?;
                    let kind = result.steps[a].0;
                    if result.steps[b].0 != kind {
                        return None;
                    }
                    result.push(kind, Step::Binary(*op, a, b))
                }
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Function(FunctionOp::Round),
                            receiver: None,
                            receiver_place: None,
                        },
                    args,
                    type_args,
                } if type_args.is_empty() => {
                    let [arg] = args.as_slice() else { return None };
                    let input = result.read(&vars, &arg.value)?;
                    if arg.writeback_place.is_some() || result.steps[input].0 != Float64 {
                        return None;
                    }
                    result.push(Int64, Step::Round(input))
                }
                Rvalue::Call { .. } => {
                    let (_, []) = call(instruction, RuntimeOp::Str(StrOp::ByteLen), text?)? else {
                        return None;
                    };
                    result.push(Int64, Step::ByteLen)
                }
                _ => return None,
            };
            let kind = result.steps[id].0;
            if names.iter().any(|f| f == target) {
                if kind != Int64 {
                    return None;
                }
            } else {
                let ty = visitor
                    .function
                    .local_types
                    .iter()
                    .find(|l| l.name == target)?;
                let expected = if kind == Int64 { "int64" } else { "float64" };
                if !target.starts_with('%') || ty.ty != Type::named(expected) {
                    return None;
                }
            }
            vars.insert(target.to_owned(), id);
        }
        result.result = names.iter().map(|name| vars[name]).collect();
        Some(result)
    }
}

/// An exhaustive match with a common return. Follow edges, never the
/// printed block names. A guard, early return or extra effect invalidates
/// the entire plan. Both container arms must visit all children in order.
pub(super) fn plan<'a>(function: &'a MirFunction, fields: &[&str]) -> Option<Walk<'a>> {
    let [node, state] = function.params.as_slice() else {
        return None;
    };
    if function.receiver.is_some()
        || function.return_type != Type::Unit
        || node.passing != MirReceiverKind::Borrow
        || node.ty != Type::named("json.Value")
        || state.passing != MirReceiverKind::BorrowMut
        || fields.is_empty()
        || fields.len() > 16
    {
        return None;
    }
    let visitor = Visitor {
        function,
        blocks: function
            .blocks
            .iter()
            .map(|b| (b.label.as_str(), b))
            .collect(),
        node: &node.name,
        state: &state.name,
    };
    let mut label = function.entry.as_str();
    let mut seen = HashSet::new();
    let mut arms = Vec::new();
    for _ in 0..7 {
        let test = visitor.block(label)?;
        let Terminator::Match {
            scrutinee: Operand::Place(name),
            arms: tests,
            otherwise,
        } = &test.terminator
        else {
            return None;
        };
        let [case] = tests.as_slice() else {
            return None;
        };
        let variant = case.variant_name.as_deref()?;
        if name != visitor.node
            || !test.instructions.is_empty()
            || case.wildcard
            || case.enum_name.as_deref() != Some("json.Value")
            || !seen.insert(variant)
        {
            return None;
        }
        let tags = FunctionCompiler::json_tape_tags(variant)?;
        let binding = visitor.block(&case.label)?;
        let payload = match binding.instructions.as_slice() {
            [] => None,
            [Instruction::Assign {
                target,
                value:
                    Rvalue::VariantPayload {
                        scrutinee: Operand::Place(source),
                        variant_name,
                        index: 0,
                    },
            }] if source == visitor.node && variant_name == variant => Some(target.as_str()),
            _ => return None,
        };
        let arm = visitor.block(go(binding)?)?;
        arms.push((tags, variant, payload, arm));
        label = otherwise;
    }
    let exit = visitor.block(label)?;
    if !exit.instructions.is_empty()
        || !matches!(exit.terminator, Terminator::Return(Operand::Unit))
    {
        return None;
    }
    let mut walk = Walk {
        arms: Vec::new(),
        exit: label,
    };
    for (tags, variant, payload, arm) in arms {
        let code = match variant {
            "Array" | "Object" => visitor.children(arm, payload?, variant == "Object", label)?,
            _ if go(arm)? == label => &arm.instructions,
            _ => return None,
        };
        let update = Update::trace(&visitor, fields, variant, payload, code)?;
        walk.arms.push((tags, update));
    }
    Some(walk)
}

impl FunctionCompiler<'_> {
    fn emit_json_update(
        &mut self,
        update: &Update,
        node: Val,
        fields: &[Val],
        fallback: Blk,
    ) -> Vec<Val> {
        let flags = MemFlags::trusted();
        let mut values = Vec::with_capacity(update.steps.len());
        for &(kind, step) in &update.steps {
            let value = match step {
                Step::Field(i) => fields[i],
                Step::Int(v) => self.builder.iconst(types::I64, v),
                Step::Float(v) => self.builder.f64const(v),
                Step::IntegerPayload => {
                    self.builder
                        .load(types::I64, flags, node, json_tape::NODE_SCALAR_OFFSET)
                }
                Step::FloatPayload => {
                    self.builder
                        .load(types::F64, flags, node, json_tape::NODE_SCALAR_OFFSET)
                }
                Step::ByteLen => self
                    .builder
                    .uload32(flags, node, json_tape::NODE_LENGTH_OFFSET),
                Step::Binary(op, a, b) if kind == ScalarKind::Float64 => match op {
                    BinaryOp::Add => self.builder.fadd(values[a], values[b]),
                    BinaryOp::Sub => self.builder.fsub(values[a], values[b]),
                    _ => self.builder.fmul(values[a], values[b]),
                },
                Step::Binary(op, a, b) => {
                    let (value, overflow) = match op {
                        BinaryOp::Add => self.builder.sadd_overflow(values[a], values[b]),
                        BinaryOp::Sub => self.builder.ssub_overflow(values[a], values[b]),
                        _ => self.builder.smul_overflow(values[a], values[b]),
                    };
                    let ok = self.builder.create_block();
                    self.builder.brif(overflow, fallback, &[], ok, &[]);
                    self.builder.switch_to_block(ok);
                    self.builder.seal_block(ok);
                    value
                }
                Step::Round(input) => {
                    // Both endpoints are exactly representable. Adjacent
                    // f64s here are already integral. Exclude NaN, infinity
                    // and out-of-range values before calling round.
                    let x = values[input];
                    let low = self.builder.f64const(-9_223_372_036_854_775_808.0);
                    let high = self.builder.f64const(9_223_372_036_854_775_808.0);
                    let above = self.builder.fcmp(FloatCC::GreaterThanOrEqual, x, low);
                    let below = self.builder.fcmp(FloatCC::LessThan, x, high);
                    let valid = self.builder.band(above, below);
                    let ok = self.builder.create_block();
                    self.builder.brif(valid, ok, &[], fallback, &[]);
                    self.builder.switch_to_block(ok);
                    self.builder.seal_block(ok);
                    self.runtime_call_results(self.runtime[RuntimeFn::RoundF64], &[x])[0]
                }
            };
            values.push(value);
        }
        update.result.iter().map(|&id| values[id]).collect()
    }

    /// Called before the ordinary entry, only for functions that update
    /// their arguments by return value. A sink could observe partial
    /// changes if a later operation fails.
    pub(super) fn emit_json_walk(&mut self, function: &MirFunction) -> Result<(), String> {
        let [node, state] = function.params.as_slice() else {
            return Ok(());
        };
        if node.ty != Type::named("json.Value")
            || !self.variables.contains_key(&node.name)
            || !self.variables.contains_key(&state.name)
            || self.raw_cells.contains_key(&state.name)
            || self.local_type(&node.name)? != DirectType::Opaque(node.ty.clone())
        {
            return Ok(());
        }
        let DirectType::PlainClass(class) = self.local_type(&state.name)? else {
            return Ok(());
        };
        if class.c_layout.is_some()
            || class
                .fields
                .iter()
                .any(|f| f.ty != DirectType::Scalar(ScalarKind::Int64))
        {
            return Ok(());
        }
        let names: Vec<_> = class.fields.iter().map(|f| f.name.as_str()).collect();
        let Some(walk) = plan(function, &names) else {
            return Ok(());
        };
        let root = self.load_root(&node.name)?.values[0];
        let initial = self.load_root(&state.name)?;
        let fallback = self.builder.create_block();
        let start = self.builder.create_block();
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let access = self.emit_list_access(root, &layout);
        let tape = self.builder.icmp_imm(
            IntCC::Equal,
            access,
            i64::from(aura_runtime::native_runtime::JSON_TAPE_ACCESS),
        );
        self.builder.brif(tape, start, &[], fallback, &[]);
        self.builder.switch_to_block(start);
        self.builder.seal_block(start);

        // The root keeps the immutable tape alive for the whole function.
        // Its view spans exactly this subtree, including nested object keys.
        let first = self.class_block(root);
        let count = self
            .builder
            .load(types::I64, MemFlags::trusted(), root, layout.len_offset);
        let bytes = self.builder.imul_imm(count, json_tape::NODE_SIZE);
        let end = self.builder.iadd(first, bytes);
        let head = self.builder.create_block();
        let advance = self.builder.create_block();
        let cursor = self.builder.append_block_param(head, types::I64);
        let fields: Vec<_> = names
            .iter()
            .map(|_| self.builder.append_block_param(head, types::I64))
            .collect();
        let result: Vec<_> = names
            .iter()
            .map(|_| self.builder.append_block_param(advance, types::I64))
            .collect();
        let mut args = vec![first];
        args.extend(&initial.values);
        let nonempty = self.builder.icmp_imm(IntCC::NotEqual, count, 0);
        self.builder.brif(nonempty, head, &args, fallback, &[]);
        self.builder.switch_to_block(head);
        let key = self.builder.uload8(
            types::I64,
            MemFlags::trusted(),
            cursor,
            json_tape::NODE_KEY_OFFSET,
        );
        let skip = self.builder.icmp_imm(IntCC::NotEqual, key, 0);
        let test = self.builder.create_block();
        self.builder.brif(skip, advance, &fields, test, &[]);
        self.builder.switch_to_block(test);
        self.builder.seal_block(test);
        for (tags, update) in &walk.arms {
            let matched = self.json_node_tag_in(cursor, *tags);
            let apply = self.builder.create_block();
            let other = self.builder.create_block();
            self.builder.brif(matched, apply, &[], other, &[]);
            self.builder.switch_to_block(apply);
            self.builder.seal_block(apply);
            let values = self.emit_json_update(update, cursor, &fields, fallback);
            self.builder.jump(advance, &values);
            self.builder.switch_to_block(other);
            self.builder.seal_block(other);
        }
        self.builder.jump(fallback, &[]);
        self.builder.switch_to_block(advance);
        self.builder.seal_block(advance);
        let next = self.builder.iadd_imm(cursor, json_tape::NODE_SIZE);
        let more = self.builder.icmp(IntCC::NotEqual, next, end);
        let done = self.builder.create_block();
        let mut args = vec![next];
        args.extend(&result);
        self.builder.brif(more, head, &args, done, &[]);
        self.builder.seal_block(head);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.store_root(
            &state.name,
            ValueRef {
                values: result,
                ty: initial.ty,
            },
        )?;
        self.builder.jump(self.compiled_block_id(walk.exit)?, &[]);

        self.builder.switch_to_block(fallback);
        self.blocks.insert(function.entry.clone(), fallback);
        Ok(())
    }
}
