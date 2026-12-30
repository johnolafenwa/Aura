//! Build a literal join directly when a private list receives only appends.
//! The parts still execute at their original sites. Size errors wait for
//! the join so an earlier return or trap wins.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};
use std::sync::Arc;

#[derive(Clone)]
pub(super) enum Join {
    Local { separator: Arc<str>, status: Var },
    Buffered(Arc<str>),
    Parameter,
}

type Slot<'a> = (&'a str, usize);

#[derive(Default)]
struct Uses<'a> {
    separator: Option<&'a str>,
    forwarded: Vec<Slot<'a>>,
    pushed: bool,
}

/// A local has one final join, followed immediately by its release.
/// A mutable parameter can only append and pass the handle on. Nobody
/// may inspect, replace, capture, alias or return the list.
fn uses<'a>(function: &'a MirFunction, init: Option<&Instruction>, name: &str) -> Option<Uses<'a>> {
    use super::list_snapshots::root;
    let mut mentions = Vec::new();
    let mut uses = Uses::default();
    for block in &function.blocks {
        if terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(|p| root(p) == name)
        {
            return None;
        }
        for (index, inst) in block.instructions.iter().enumerate() {
            if init.is_some_and(|init| {
                std::ptr::eq(init, inst)
                    || matches!(inst, Instruction::Release { place } if place == name)
            }) {
                continue;
            }
            if matches!(inst, Instruction::Assign { target, .. } if root(target) == name) {
                return None;
            }
            mentions.clear();
            instruction_place_mentions(inst, &mut mentions);
            let count = mentions.iter().filter(|p| root(p) == name).count();
            if count == 0 {
                continue;
            }
            let Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee,
                        args,
                        type_args,
                    },
                ..
            } = inst
            else {
                return None;
            };
            if let CallTarget::Name(callee) = callee {
                // The value and its writeback must be the only mentions.
                // A resolved named call has one argument per parameter.
                if count != 2 || !type_args.is_empty() {
                    return None;
                }
                let slot = args.iter().position(|arg| {
                    matches!(&arg.value, Operand::Place(place) if place == name)
                        && arg.writeback_place.as_deref() == Some(name)
                })?;
                uses.forwarded.push((callee, slot));
                continue;
            }
            let CallTarget::Runtime {
                op,
                receiver,
                receiver_place,
            } = callee
            else {
                return None;
            };
            let [MirArg {
                value,
                writeback_place: None,
                ..
            }] = args.as_slice()
            else {
                return None;
            };
            match (op, receiver, receiver_place, value) {
                (RuntimeOp::List(ListOp::Push), Some(Operand::Place(list)), Some(place), value)
                    if list == name
                        && place == name
                        && count == 2
                        && matches!(value, Operand::String(_) | Operand::MovePlace(_)) =>
                {
                    uses.pushed = true;
                }
                (
                    RuntimeOp::Str(StrOp::Join),
                    Some(Operand::String(text)),
                    None,
                    Operand::Place(list),
                ) if init.is_some() && list == name && uses.separator.is_none() => {
                    if !matches!(block.instructions.get(index + 1), Some(Instruction::Release {place}) if place == name)
                    {
                        return None;
                    }
                    uses.separator = Some(text);
                }
                _ => return None,
            }
        }
    }
    (uses.pushed || !uses.forwarded.is_empty()).then_some(uses)
}

struct Root<'a> {
    name: &'a str,
    separator: &'a str,
    buffered: bool,
}

#[derive(Default)]
pub(super) struct Plan<'a> {
    roots: HashMap<&'a str, Vec<Root<'a>>>,
    parameters: HashMap<&'a str, HashSet<usize>>,
}

/// Start with parameters whose local uses are safe. Remove any that
/// forward to a slot which may observe the list. Self and mutual recursion
/// are safe only if every edge stays in the remaining set.
pub(super) fn plan(module: &MirModule) -> Plan<'_> {
    let mut plan = Plan::default();
    let mut candidates = HashMap::new();
    let mut roots = Vec::new();
    for function in &module.functions {
        let name = function.name.as_str();
        if function.receiver.is_none() {
            for (index, param) in function.params.iter().enumerate() {
                if param.passing == MirReceiverKind::BorrowMut
                    && param.ty == Type::Named("list".into(), vec![Type::named("str")])
                {
                    if let Some(uses) = uses(function, None, &param.name) {
                        candidates.insert((name, index), uses.forwarded);
                    }
                }
            }
        }
        let instructions = || function.blocks.iter().flat_map(|b| &b.instructions);
        if !instructions().any(|inst| {
            matches!(
                inst,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Runtime {
                            op: RuntimeOp::Str(StrOp::Join),
                            ..
                        },
                        ..
                    },
                    ..
                }
            )
        }) {
            continue;
        }
        for inst in instructions() {
            let Instruction::Assign {
                target,
                value:
                    Rvalue::VecLiteral {
                        elements,
                        element_type,
                    },
            } = inst
            else {
                continue;
            };
            // Literal strings have no evaluation or release to move.
            // A computed initializer still needs the ordinary list.
            if !elements
                .iter()
                .all(|item| matches!(item, Operand::String(_)))
                || *element_type != Type::named("str")
                || target.contains(['.', '['])
                || function.params.iter().any(|p| p.name == *target)
            {
                continue;
            }
            if let Some(Uses {
                separator: Some(separator),
                forwarded,
                ..
            }) = uses(function, Some(inst), target)
            {
                let root = Root {
                    name: target,
                    separator,
                    buffered: !forwarded.is_empty(),
                };
                roots.push((name, root, forwarded));
            }
        }
    }
    let mut safe = candidates.keys().copied().collect::<HashSet<_>>();
    loop {
        let before = safe.len();
        for (slot, edges) in &candidates {
            if edges.iter().any(|other| !safe.contains(other)) {
                safe.remove(slot);
            }
        }
        if safe.len() == before {
            break;
        }
    }
    // Leave unrelated helpers alone. A reachable helper can have other
    // callers, so its appends still have to accept ordinary lists.
    let mut pending = Vec::new();
    for (name, root, edges) in roots {
        if edges.iter().all(|slot| safe.contains(slot)) {
            plan.roots.entry(name).or_default().push(root);
            pending.extend(edges);
        }
    }
    while let Some((name, index)) = pending.pop() {
        if plan.parameters.entry(name).or_default().insert(index) {
            pending.extend(&candidates[&(name, index)]);
        }
    }
    plan
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_joins(&mut self, function: &MirFunction, plan: &Plan<'_>) {
        let name = function.name.as_str();
        if let Some(slots) = plan.parameters.get(name) {
            for &slot in slots {
                self.private_joins
                    .insert(function.params[slot].name.clone(), Join::Parameter);
            }
        }
        if let Some(roots) = plan.roots.get(name) {
            for root in roots {
                if !self.owns_counted_handle(root.name)
                    || self.str_literal_lists.contains(root.name)
                {
                    continue;
                }
                let join = if root.buffered {
                    Join::Buffered(root.separator.into())
                } else {
                    Join::Local {
                        separator: root.separator.into(),
                        status: self.declare_word_var(),
                    }
                };
                self.private_joins.insert(root.name.into(), join);
            }
        }
    }

    pub(super) fn begin_join(&mut self, name: &str, elements: &[Operand]) -> Result<(), String> {
        let call = match self.private_joins[name].clone() {
            Join::Local { status, .. } => {
                let (ptr, zero) = self.string_constant(b"")?;
                self.builder.def_var(status, zero);
                self.builder
                    .call(self.runtime[RuntimeFn::FormatBegin], &[ptr, zero])
            }
            Join::Buffered(separator) => {
                let (ptr, len) = self.string_constant(separator.as_bytes())?;
                self.builder
                    .call(self.runtime[RuntimeFn::JoinBufferBegin], &[ptr, len])
            }
            Join::Parameter => unreachable!("append-only parameters have no assignment"),
        };
        // The original list's word owns the builder on every exit path.
        let value = self.owned_opaque_result(
            call.results,
            Type::Named("list".into(), vec![Type::named("str")]),
        );
        let builder = value.values[0];
        self.store_root(name, value)?;
        // Push even an empty initial part. It still counts when the
        // next part decides whether to insert the separator.
        for item in elements {
            self.push_join_part(self.private_joins[name].clone(), builder, item)?;
        }
        Ok(())
    }

    pub(super) fn push_join_part(
        &mut self,
        join: Join,
        builder: Val,
        operand: &Operand,
    ) -> Result<(), String> {
        let mut release = None;
        let (ptr, len) = if let Operand::String(text) = operand {
            self.string_constant(text.as_bytes())?
        } else if let Some(words) = self.take_deferred_str_copy(operand) {
            release = words.released;
            (words.ptr, words.len)
        } else {
            let value = self
                .load_operand_as_opaque_direct(operand, &DirectType::Opaque(Type::named("str")))?;
            if !matches!(join, Join::Local { .. }) {
                // Transfer a moved box as usual. A fused copy can hand
                // over a view instead, with zero in the box word.
                let owned = self.transfer_owned_opaque_value(&value);
                let zero = self.builder.iconst(types::I64, 0);
                let (ptr, len) = self.pushed_str_view.take().unwrap_or((zero, zero));
                self.builder.call(
                    self.runtime[RuntimeFn::JoinBufferPush],
                    &[builder, owned, ptr, len],
                );
                return Ok(());
            }
            let boxed = value.values[0];
            if let Some((ptr, len)) = self.pushed_str_view.take() {
                // A fused element copy can miss its view. Its fallback
                // hands over a real box instead of the two view words.
                let copy = self.builder.create_block();
                let ready = self.builder.create_block();
                let bytes = self.builder.append_block_param(ready, types::I64);
                let size = self.builder.append_block_param(ready, types::I64);
                self.builder.brif(boxed, copy, &[], ready, &[ptr, len]);
                self.builder.switch_to_block(copy);
                self.builder.seal_block(copy);
                let (ptr, len) = self.str_box_words(boxed);
                self.builder.jump(ready, &[ptr, len]);
                self.builder.switch_to_block(ready);
                self.builder.seal_block(ready);
                (bytes, size)
            } else {
                self.str_box_words(boxed)
            }
        };
        if let Join::Local { separator, status } = join {
            let state = self.builder.use_var(status);
            let (sep, size) = self.string_constant(separator.as_bytes())?;
            let call = self.builder.call(
                self.runtime[RuntimeFn::JoinPush],
                &[builder, state, sep, size, ptr, len],
            );
            self.builder.def_var(status, call.results[0]);
        } else {
            let zero = self.builder.iconst(types::I64, 0);
            self.builder.call(
                self.runtime[RuntimeFn::JoinBufferPush],
                &[builder, zero, ptr, len],
            );
        }
        if let Some(owner) = release {
            self.release_view_arguments(vec![owner]);
        }
        Ok(())
    }

    pub(super) fn finish_join(&mut self, name: &str) -> Result<ValueRef, String> {
        let moved = self.take_place(name)?;
        let builder = self.transfer_owned_opaque_value(&moved);
        let call = match &self.private_joins[name] {
            Join::Local { status, .. } => {
                let status = self.builder.use_var(*status);
                self.builder
                    .call(self.runtime[RuntimeFn::JoinFinish], &[builder, status])
            }
            Join::Buffered(_) => self
                .builder
                .call(self.runtime[RuntimeFn::JoinBufferFinish], &[builder]),
            Join::Parameter => unreachable!("append-only parameters cannot read the result"),
        };
        Ok(self.owned_opaque_result(call.results, Type::named("str")))
    }
}
