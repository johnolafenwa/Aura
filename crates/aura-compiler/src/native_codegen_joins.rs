//! Build `separator.join(parts)` directly when an empty local list
//! only receives appends and has a single final join. The original
//! instruction still evaluates each part. A pending size error follows
//! the builder until the join, so earlier returns and traps win.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

#[derive(Clone)]
pub(super) struct Join {
    separator: std::sync::Arc<str>,
    status: Var,
}

/// Every path from an executed join must release the list immediately.
/// Other paths may leave without observing it.
fn separator<'a>(function: &'a MirFunction, init: &Instruction, name: &str) -> Option<&'a str> {
    use super::list_snapshots::root;
    let mut mentions = Vec::new();
    let mut separator = None;
    let mut appended = false;
    for block in &function.blocks {
        if terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(|p| root(p) == name)
        {
            return None;
        }
        for (index, inst) in block.instructions.iter().enumerate() {
            if std::ptr::eq(init, inst)
                || matches!(inst, Instruction::Release { place } if place == name)
            {
                continue;
            }
            if matches!(inst, Instruction::Assign { target, .. } if root(target) == name) {
                return None;
            }
            mentions.clear();
            instruction_place_mentions(inst, &mut mentions);
            if !mentions.iter().any(|p| root(p) == name) {
                continue;
            }
            let Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op,
                                receiver,
                                receiver_place,
                            },
                        args,
                        ..
                    },
                ..
            } = inst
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
                        && matches!(value, Operand::String(_) | Operand::MovePlace(_)) =>
                {
                    if matches!(value, Operand::MovePlace(p) if root(p) == name) {
                        return None;
                    }
                    appended = true;
                }
                (
                    RuntimeOp::Str(StrOp::Join),
                    Some(Operand::String(text)),
                    None,
                    Operand::Place(list),
                ) if list == name && separator.is_none() => {
                    if !matches!(block.instructions.get(index + 1), Some(Instruction::Release {place}) if place == name)
                    {
                        return None;
                    }
                    separator = Some(text.as_str());
                }
                _ => return None,
            }
        }
    }
    separator.filter(|_| appended)
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_joins(&mut self, function: &MirFunction) {
        if !function
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|inst| {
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
            })
        {
            return;
        }
        for inst in function.blocks.iter().flat_map(|b| &b.instructions) {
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
            if !elements.is_empty()
                || *element_type != Type::named("str")
                || target.contains(['.', '['])
                || !self.owns_counted_handle(target)
                || function.params.iter().any(|p| p.name == *target)
                || self.str_literal_lists.contains(target)
            {
                continue;
            }
            if let Some(sep) = separator(function, inst, target) {
                let status = self.declare_word_var();
                self.private_joins.insert(
                    target.clone(),
                    Join {
                        separator: sep.into(),
                        status,
                    },
                );
            }
        }
    }

    pub(super) fn begin_join(&mut self, name: &str) -> Result<(), String> {
        let (ptr, zero) = self.string_constant(b"")?;
        let status = self.private_joins[name].status;
        self.builder.def_var(status, zero);
        let call = self
            .builder
            .call(self.runtime[RuntimeFn::FormatBegin], &[ptr, zero]);
        // The list's only word owns this ordinary string box, including
        // on paths which leave before the join. No list operation apart
        // from the appends and join can read it.
        let value = self.owned_opaque_result(
            call.results,
            Type::Named("list".into(), vec![Type::named("str")]),
        );
        self.store_root(name, value)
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
            // The regular operand loader takes ownership of a moved box
            // for this instruction. Only its bytes go into the builder.
            let value = self
                .load_operand_as_opaque_direct(operand, &DirectType::Opaque(Type::named("str")))?;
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
        let status = self.builder.use_var(join.status);
        let (sep, size) = self.string_constant(join.separator.as_bytes())?;
        let call = self.builder.call(
            self.runtime[RuntimeFn::JoinPush],
            &[builder, status, sep, size, ptr, len],
        );
        self.builder.def_var(join.status, call.results[0]);
        if let Some(owner) = release {
            self.release_view_arguments(vec![owner]);
        }
        Ok(())
    }

    pub(super) fn finish_join(&mut self, name: &str) -> Result<ValueRef, String> {
        let status = self.builder.use_var(self.private_joins[name].status);
        let moved = self.take_place(name)?;
        let builder = self.transfer_owned_opaque_value(&moved);
        let call = self
            .builder
            .call(self.runtime[RuntimeFn::JoinFinish], &[builder, status]);
        Ok(self.owned_opaque_result(call.results, Type::named("str")))
    }
}
