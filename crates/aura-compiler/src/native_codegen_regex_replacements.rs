//! Count Unicode scalars directly when a regex replacement only supplies
//! a length. Keep the original call on failure so even an oversized
//! expansion reports its diagnostic inside the standard library method.

use super::range_loops::assigned;
use super::*;

pub(super) fn standard_method(function: &MirFunction) -> Option<bool> {
    if function.module_name != "regex" || function.source_path.is_some() {
        return None;
    }
    let (op, all) = match function.name.as_str() {
        "regex::Regex.replace" => (FunctionOp::RegexReplace, false),
        "regex::Regex.replace_all" => (FunctionOp::RegexReplaceAll, true),
        _ => return None,
    };
    let [body] = function.blocks.as_slice() else {
        return None;
    };
    let [inst] = body.instructions.as_slice() else {
        return None;
    };
    let (
        target,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::Function(called),
                    receiver: None,
                    ..
                },
            args,
            ..
        },
    ) = assigned(inst)?
    else {
        return None;
    };
    let [text, replacement] = function.params.as_slice() else {
        return None;
    };
    (*called == op
        && function.receiver == Some(MirReceiverKind::Borrow)
        && text.passing == MirReceiverKind::Borrow
        && replacement.passing == MirReceiverKind::Borrow
        && args.len() == 3
        && args.iter().zip(["self.number", &text.name, &replacement.name]).all(|(arg, p)|
            arg.writeback_place.is_none() && matches!(&arg.value, Operand::Place(name) if name == p))
        && matches!(&body.terminator, Terminator::Return(Operand::MovePlace(name)) if name == target))
        .then_some(all)
}

impl FunctionCompiler<'_> {
    pub(super) fn regex_replacement_length(
        &mut self,
        references: &durations::References<'_>,
        block: &BasicBlock,
        pos: usize,
    ) -> Result<Option<usize>, String> {
        let inst = &block.instructions[pos..];
        let Some((
            temp,
            call @ Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(pattern),
                        dispatch: Some(MethodDispatch::Static { function }),
                        ..
                    },
                args,
                type_args,
            },
        )) = assigned(&inst[0])
        else {
            return Ok(None);
        };
        let Some(&all) = self.program_shapes.regex_replacements.get(function) else {
            return Ok(None);
        };
        let text = DirectType::Opaque(Type::named("str"));
        let int = DirectType::Scalar(ScalarKind::Int64);
        if !type_args.is_empty()
            || !temp.starts_with("%t")
            || !self.owns_counted_handle(temp)
            || args.len() != 2
            || !args.iter().all(|a| {
                a.writeback_place.is_none()
                    && a.name.is_none()
                    && match &a.value {
                        Operand::String(_) => true,
                        Operand::Place(p) => self.variable_types.get(p) == Some(&text),
                        _ => false,
                    }
            })
        {
            return Ok(None);
        }

        // The compiler can move the result into a named string. Keep a
        // scalar read between the replacement and the length in place.
        // The matched pattern or one of the arguments may be dropped
        // immediately after the call. Emit that release after both paths.
        let release = matches!(inst.get(1), Some(Instruction::Release { place }) if place != temp);
        let mut i = 1 + usize::from(release);
        let source = match inst.get(i).and_then(assigned) {
            Some((name, Rvalue::Use(Operand::MovePlace(p))))
                if p == temp && references.count(temp) == 2 && self.owns_counted_handle(name) =>
            {
                i += 1;
                name
            }
            _ => temp,
        };
        let read = matches!(inst.get(i).and_then(assigned),
            Some((target, Rvalue::Use(Operand::Place(_)))) if target.starts_with("%t")
                && self.variable_types.get(target) == Some(&int));
        i += usize::from(read);
        let Some((
            target,
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Str(StrOp::Len),
                        receiver: Some(Operand::Place(value)),
                        receiver_place: Some(place),
                    },
                args: len_args,
                ..
            },
        )) = inst.get(i).and_then(assigned)
        else {
            return Ok(None);
        };
        // Definition, both mentions in len (receiver and receiver place),
        // and the release. No other use may observe the missing string.
        if value != source
            || place != source
            || !len_args.is_empty()
            || !target.starts_with("%t")
            || self.variable_types.get(target) != Some(&int)
            || references.count(source) != 4
            || !matches!(inst.get(i+1), Some(Instruction::Release { place }) if place == source)
        {
            return Ok(None);
        }

        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let number = self.load_place(&format!("{pattern}.number"))?.values[0];
        let input = self.load_operand(&args[0].value)?;
        let replacement = self.load_operand(&args[1].value)?;
        let mode = self.builder.iconst(types::I64, i64::from(all));
        let count = self
            .builder
            .call(
                self.runtime[RuntimeFn::RegexReplacementLength],
                &[number, input.values[0], replacement.values[0], mode],
            )
            .results[0];
        self.release_all_temporary_owned();

        let slow = self.builder.create_block();
        let ready = self.builder.create_block();
        self.builder.append_block_param(ready, types::I64);
        let ok = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, count, 0);
        self.builder.brif(ok, ready, &[count], slow, &[]);
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        let result = self.compile_rvalue_for_target(call, &text)?;
        let length = self
            .builder
            .call(self.runtime[RuntimeFn::StringLen], &[result.values[0]])
            .results[0];
        self.release_all_temporary_owned();
        self.builder.jump(ready, &[length]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        let result = self.builder.block_params(ready)[0];
        if release {
            self.current_snapshot_instruction = pos + 1;
            self.compile_instruction(&block.label, pos + 1, &inst[1])?;
        }
        if read {
            self.current_snapshot_instruction = pos + i - 1;
            self.compile_instruction(&block.label, pos + i - 1, &inst[i - 1])?;
        }
        self.current_snapshot_instruction = pos + i;
        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        self.store_place(
            target,
            ValueRef {
                values: vec![result],
                ty: int,
            },
        )?;
        Ok(Some(i + 1))
    }
}
