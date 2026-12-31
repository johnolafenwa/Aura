//! Text cut out of a byte buffer and appended to a list.
//!
//! ```text
//! match own str.from_bytes(data[start:at]):
//!     case Result.Ok(value):
//!         fields.append(value)
//! ```
//!
//! is how a parser written over bytes keeps its fields. The text went into
//! a box, the box into the `Result`'s slot, and the append took the text out
//! of the box and freed it. When the `Ok` arm begins with the append and
//! nothing else names the text, the call that checks the bytes appends them
//! too, and answers only whether it did. The slot then holds that answer,
//! which the match tests as it tests a box, and the arm skips what the call
//! has done.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

/// One such append.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CutAppend {
    /// The list the text joins.
    pub(super) list: String,
    /// The bytes the text is checked from.
    pub(super) bytes: String,
    /// The `Result` the arm takes its payload out of.
    pub(super) matched: String,
    /// The locals that hold the text in the arm, and the append's result.
    pub(super) payload: String,
    pub(super) text: String,
    pub(super) appended: String,
}

/// The appends of `function`, by the local each `str.from_bytes` assigns.
pub(super) fn cut_appends(function: &MirFunction) -> HashMap<String, CutAppend> {
    let mut entered = HashMap::<&str, usize>::new();
    entered.insert(&function.entry, 1);
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for label in super::elements::successors(&block.terminator) {
            *entered.entry(label).or_default() += 1;
        }
        let mut places = terminator_place_mentions(&block.terminator);
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut places);
            if let Instruction::Assign { target, .. } = instruction {
                places.push(target);
            }
        }
        for place in places {
            *mentions.entry(root(place)).or_default() += 1;
        }
    }
    let only_from = |label: &str| {
        let block = function.blocks.iter().find(|block| block.label == label)?;
        (entered.get(label) == Some(&1)).then_some(block)
    };
    let mut appends = HashMap::new();
    for block in &function.blocks {
        let [.., Instruction::Assign {
            target: result,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Host(builtin),
                            ..
                        },
                    args,
                    ..
                },
        }, Instruction::Release { place: released }, Instruction::Assign {
            target: matched,
            value: Rvalue::Use(Operand::MovePlace(moved)),
        }] = block.instructions.as_slice()
        else {
            continue;
        };
        let [MirArg {
            value: Operand::Place(bytes),
            ..
        }] = args.as_slice()
        else {
            continue;
        };
        let Terminator::Match {
            scrutinee: Operand::Place(scrutinee),
            arms,
            ..
        } = &block.terminator
        else {
            continue;
        };
        let [arm] = arms.as_slice() else {
            continue;
        };
        if !lookups::is_str_from_bytes(*builtin)
            || moved != result
            || released != bytes
            || scrutinee != matched
            || arm.wildcard
            || arm.variant_name.as_deref() != Some("Ok")
        {
            continue;
        }
        // The arm lies behind an empty block of its own.
        let Some(mut taken) = only_from(&arm.label) else {
            continue;
        };
        if let (true, Terminator::Goto(label)) = (taken.instructions.is_empty(), &taken.terminator)
        {
            let Some(next) = only_from(label) else {
                continue;
            };
            taken = next;
        }
        let [Instruction::Assign {
            target: payload,
            value:
                Rvalue::VariantPayload {
                    scrutinee: Operand::MovePlace(source),
                    index: 0,
                    ..
                },
        }, Instruction::Assign {
            target: text,
            value: Rvalue::Use(Operand::MovePlace(named)),
        }, Instruction::Assign {
            target: appended,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::List(ListOp::Push),
                            receiver: Some(Operand::Place(list)),
                            receiver_place: Some(place),
                        },
                    args,
                    ..
                },
        }, ..] = taken.instructions.as_slice()
        else {
            continue;
        };
        let pushes_text = matches!(args.as_slice(), [arg]
            if arg.writeback_place.is_none()
                && matches!(&arg.value, Operand::MovePlace(value) if value == text));
        let named_twice = |local: &str| !local.contains('.') && mentions.get(local) == Some(&2);
        if source == matched
            && named == payload
            && pushes_text
            && place == list
            && !list.contains('.')
            && list != bytes
            && [result, payload, text]
                .into_iter()
                .all(|local| named_twice(local))
        {
            appends.insert(
                result.clone(),
                CutAppend {
                    list: list.clone(),
                    bytes: bytes.clone(),
                    matched: matched.clone(),
                    payload: payload.clone(),
                    text: text.clone(),
                    appended: appended.clone(),
                },
            );
        }
    }
    appends
}

fn root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_cut_appends(&mut self, function: &MirFunction) {
        let text_list = DirectType::Opaque(Type::Named("list".into(), vec![Type::named("str")]));
        let mut appends = cut_appends(function);
        appends.retain(|result, append| {
            self.lookup_slots.contains(result)
                && self.lookup_slots.contains(&append.matched)
                && !self.map_word_slots.contains_key(result)
                && self.text_byte_slices.contains(&append.bytes)
                && self.variable_types.get(&append.list) == Some(&text_list)
                && !self.view_places.contains_key(&append.list)
                && !self.loan_locals.contains(&append.list)
                && !self.lent_elements.contains_key(&append.list)
                && !self.private_lists.contains_key(&append.list)
                // A list that is only appended to and joined holds the text
                // joined so far, not a list the call could append to.
                && !self.private_joins.contains_key(&append.list)
        });
        self.cut_appends = appends;
    }

    /// Compiles the `str.from_bytes` that `result` holds as the check and
    /// the append in one call. Returns false for any other assignment.
    pub(super) fn compile_cut_append(&mut self, result: &str) -> std::result::Result<bool, String> {
        let Some(append) = self.cut_appends.get(result).cloned() else {
            return Ok(false);
        };
        let Some(words) = self.byte_slice_words.remove(append.bytes.as_str()) else {
            self.cut_appends.remove(result);
            return Ok(false);
        };
        let list = self.load_root(&append.list)?;
        let mut arguments = vec![list.values[0]];
        arguments.extend(words);
        let pushed =
            self.runtime_call_results(self.runtime[RuntimeFn::VecPushByteSlice], &arguments);
        // 1 or null, which the slot keeps and tests as it does a box.
        let pushed = self.owned_opaque_result(pushed, Type::named("str"));
        let ty = self.type_of_place(result)?;
        self.store_place(
            result,
            ValueRef {
                values: pushed.values,
                ty,
            },
        )?;
        self.store_receiver_back(Some(&append.list), &list)?;
        self.cut_append_arms.insert(append.payload.clone(), append);
        Ok(true)
    }

    /// Passes over the arm's instructions that the call has done. Returns
    /// false for any other instruction.
    pub(super) fn skip_cut_append(
        &mut self,
        instruction: &Instruction,
    ) -> std::result::Result<bool, String> {
        let Instruction::Assign { target, .. } = instruction else {
            return Ok(false);
        };
        if let Some(append) = self.cut_append_arms.get(target).cloned() {
            // The slot's answer is no box, so nothing may release it.
            let answer = self.take_place(&append.matched)?;
            self.transfer_opaque_arg(&answer);
            return Ok(true);
        }
        let Some(append) = self
            .cut_append_arms
            .values()
            .find(|append| append.text == *target || append.appended == *target)
        else {
            return Ok(false);
        };
        if append.appended == *target {
            let unit = unit_value(&mut *self.builder);
            self.store_place(target, unit)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "native_codegen_cut_appends_tests.rs"]
mod tests;
