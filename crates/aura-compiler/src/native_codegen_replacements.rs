//! Adjacent literal replacements whose intermediate values never escape.
//! The runtime encodes the composed mapping and checks its size bound.

use super::*;

struct Step<'a> {
    source: &'a str,
    target: &'a str,
    from: &'a str,
    to: &'a str,
}

fn step(instruction: &Instruction) -> Option<Step<'_>> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Str(StrOp::Replace),
                        receiver: Some(Operand::Place(source)),
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    let [MirArg {
        value: Operand::String(from),
        writeback_place: None,
        ..
    }, MirArg {
        value: Operand::String(to),
        writeback_place: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    if !target.starts_with('%') || target.contains('.') || from.len() != 1 || to.is_empty() {
        return None;
    }
    Some(Step {
        source,
        target,
        from,
        to,
    })
}

/// The whole helper must be a borrowed string followed by the exact
/// chain. Another statement, branch or returned value needs a real call.
pub(super) fn replacement_helper(function: &MirFunction) -> Option<Vec<u8>> {
    let [param] = function.params.as_slice() else {
        return None;
    };
    let [block] = function.blocks.as_slice() else {
        return None;
    };
    let (first, mut rest) = block.instructions.split_first()?;
    let first = step(first)?;
    if function.receiver.is_some()
        || param.passing != MirReceiverKind::Borrow
        || param.ty != Type::named("str")
        || function.return_type != param.ty
        || first.source != param.name
    {
        return None;
    }
    let mut target = first.target;
    let mut steps = vec![(first.from, first.to)];
    while let [call, Instruction::Release { place }, tail @ ..] = rest {
        let next = step(call)?;
        if place != target || next.source != target || next.target == target || steps.len() == 16 {
            return None;
        }
        steps.push((next.from, next.to));
        target = next.target;
        rest = tail;
    }
    if !rest.is_empty()
        || !matches!(&block.terminator, Terminator::Return(Operand::MovePlace(name)) if name == target)
    {
        return None;
    }
    aura_runtime::text_methods::literal_replace_table(&steps)
}

impl FunctionCompiler<'_> {
    fn ordinary_replacement_input(&self, name: &str) -> bool {
        !self.str_slots.contains_key(name)
            && !self.deferred_str_copies.contains_key(name)
            && !self.deferred_reads.contains(name)
            && !self.split_part_locals.contains(name)
            && !self.spliced_formats.contains_key(name)
            && !self.view_places.contains_key(name)
            && !self.loan_locals.contains(name)
            && !self.lent_places.contains(name)
            && !self.lent_elements.contains_key(name)
    }

    /// When a helper directly supplies an appended part, try to append
    /// its bytes without boxing them. Keep the original call for normal
    /// lists, active limits and failures that need the helper's frame.
    pub(super) fn join_replaced(
        &mut self,
        references: &durations::References<'_>,
        block: &BasicBlock,
        pos: usize,
    ) -> Result<Option<usize>, String> {
        let inst = &block.instructions[pos..];
        let Some((
            temp,
            call @ Rvalue::Call {
                callee: CallTarget::Name(name),
                args,
                type_args,
            },
        )) = range_loops::assigned(&inst[0])
        else {
            return Ok(None);
        };
        let Some(table) = self.program_shapes.replacement_helpers.get(name) else {
            return Ok(None);
        };
        let [MirArg {
            value: Operand::Place(input),
            name: None,
            writeback_place: None,
        }] = args.as_slice()
        else {
            return Ok(None);
        };
        let release = matches!(inst.get(1), Some(Instruction::Release { place }) if place == input);
        let push = 1 + usize::from(release);
        let Some((
            result,
            ListOp::Push,
            list,
            [MirArg {
                value: Operand::MovePlace(part),
                ..
            }],
        )) = inst.get(push).and_then(private_lists::list_call)
        else {
            return Ok(None);
        };
        let text = DirectType::Opaque(Type::named("str"));
        if !matches!(
            self.private_joins.get(list),
            Some(joins::Join::Buffered(_) | joins::Join::Parameter)
        ) || self.deferred_element_retain.is_some()
            || !type_args.is_empty()
            || part != temp
            || input == temp
            || !result.starts_with("%t")
            || !temp.starts_with("%t")
            || !self.owns_str_temporary(temp)
            || !self.owns_counted_handle(temp)
            || references.count(temp) != 2
            || input.contains('.')
            || !(self.ordinary_replacement_input(input) || self.str_slots.contains_key(input))
            || self.deferred_str_copies.contains_key(input)
            || self.variable_types.get(input) != Some(&text)
        {
            return Ok(None);
        }

        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let builder = self.load_root(list)?.values[0];
        // A trim or split may have left the input in a string slot.
        // Borrow its words until the append finishes on either path.
        let (source, size) = if self.str_slots.contains_key(input) {
            let words = self.load_place_words(&args[0].value)?.expect("string slot");
            (words.ptr, words.len)
        } else {
            let boxed = self.load_root(input)?.values[0];
            self.str_box_words(boxed)
        };
        let (ptr, len) = self.string_constant(table)?;
        let ok = self
            .builder
            .call(
                self.runtime[RuntimeFn::TryJoinReplaced],
                &[builder, source, size, ptr, len],
            )
            .results[0];
        let slow = self.builder.create_block();
        let ready = self.builder.create_block();
        self.builder.brif(ok, ready, &[], slow, &[]);
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        let value = self.compile_rvalue_for_target(call, &text)?;
        let owned = self.transfer_owned_opaque_value(&value);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.call(
            self.runtime[RuntimeFn::JoinBufferPush],
            &[builder, owned, zero, zero],
        );
        self.release_all_temporary_owned();
        self.builder.jump(ready, &[]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        if release {
            self.current_snapshot_instruction = pos + 1;
            self.compile_instruction(&block.label, pos + 1, &inst[1])?;
        }
        self.current_snapshot_instruction = pos + push;
        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let unit = unit_value(&mut *self.builder);
        self.store_root(result, unit)?;
        Ok(Some(push))
    }

    /// Return the number of instructions after the first that this call
    /// covers. An ordinary borrowed string starts the chain. Every next
    /// call must take its input from the previous call and release it.
    pub(super) fn replace_chain(&mut self, instructions: &[Instruction]) -> Result<usize, String> {
        let Some(first) = step(&instructions[0]) else {
            return Ok(0);
        };
        let source = first.source;
        if !self.ordinary_replacement_input(source)
            || source.contains('.')
            || source == first.target
            || self.deferred_element_retain.is_some()
            || self.variable_types.get(source) != Some(&DirectType::Opaque(Type::named("str")))
        {
            return Ok(0);
        }
        let mut target = first.target;
        let mut steps = vec![(first.from, first.to)];
        let mut rest = &instructions[1..];
        while let [call, Instruction::Release { place }, tail @ ..] = rest {
            let Some(next) = step(call) else { break };
            if target != place
                || next.source != target
                || next.target == source
                || next.target == target
                || !self.ordinary_replacement_input(target)
                || !self.owns_str_temporary(target)
                || steps.len() == 16
            {
                break;
            }
            steps.push((next.from, next.to));
            target = next.target;
            rest = tail;
        }
        if steps.len() == 1
            || !self.ordinary_replacement_input(target)
            || !self.owns_str_temporary(target)
        {
            return Ok(0);
        }
        let Some(table) = aura_runtime::text_methods::literal_replace_table(&steps) else {
            return Ok(0);
        };
        let input = self.load_root(source)?.values[0];
        let (ptr, len) = self.string_constant(&table)?;
        let result = self.builder.call(
            self.runtime[RuntimeFn::StringReplaceTable],
            &[input, ptr, len],
        );
        let text = self.owned_opaque_result(result.results, Type::named("str"));
        self.store_root(target, text)?;
        self.release_all_temporary_owned();
        Ok(instructions.len() - rest.len() - 1)
    }
}
