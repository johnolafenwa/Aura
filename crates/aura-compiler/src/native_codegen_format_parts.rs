//! Pass already evaluated text and integers to one f-string builder.
//! Each pair holds a pointer and byte length, or an int64 and -1.
//! No code that evaluates an interpolation moves across the call.

use super::*;

impl FunctionCompiler<'_> {
    /// Limit the table to 256 bytes. A single short number already
    /// has its own fast path. Keep dynamic formatting on the usual path.
    fn simple_parts(&self, parts: &[MirFormatPart]) -> bool {
        if !(4..=16).contains(&parts.len()) {
            return false;
        }
        let mut numbers = 0;
        // A deferred copy has one owner. Consume it only once even
        // when the same source appears more than once in the f-string.
        let mut temporaries = Vec::new();
        for part in parts {
            match part {
                MirFormatPart::Literal(_) => {}
                MirFormatPart::Int64(Operand::Place(p))
                    if self.variable_types.get(p)
                        == Some(&DirectType::Scalar(ScalarKind::Int64)) =>
                {
                    numbers += 1;
                }
                MirFormatPart::Value(Operand::Place(p))
                    if p.starts_with("%t") && !p.contains(['.', '[']) =>
                {
                    if temporaries.contains(&p) {
                        return false;
                    }
                    temporaries.push(p);
                    if let Some(words) = self.spliced_formats.get(p) {
                        if words.len() != 1 {
                            return false;
                        }
                    } else if !self.deferred_str_copies.contains_key(p)
                        && !self.owns_str_temporary(p)
                    {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        numbers >= 2
    }

    /// Only called after checking every part. A retained view stays
    /// live until the runtime has copied all of its bytes.
    fn call_format_parts(
        &mut self,
        parts: &[MirFormatPart],
        file: Option<Val>,
    ) -> Result<Vec<Val>, String> {
        let slot = self
            .builder
            .create_sized_stack_slot(16 * parts.len() as u32, 3);
        let base = self.builder.stack_addr(types::I64, slot, 0);
        let mut owners = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let (value, size) = match part {
                MirFormatPart::Literal(text) => self.string_constant(text.as_bytes())?,
                MirFormatPart::Int64(n) => (
                    self.load_operand(n)?.values[0],
                    self.builder.iconst(types::I64, -1),
                ),
                MirFormatPart::Value(arg @ Operand::Place(name)) => {
                    let held = self
                        .spliced_formats
                        .remove(name)
                        .and_then(|mut words| words.pop())
                        .or_else(|| self.deferred_str_copies.remove(name));
                    if let Some(words) = held {
                        owners.extend(words.released);
                        (words.ptr, words.len)
                    } else {
                        let value = self.load_operand(arg)?;
                        self.str_box_words(value.values[0])
                    }
                }
                _ => unreachable!(),
            };
            let offset = 16 * i as i32;
            self.builder.store(MemFlags::trusted(), value, base, offset);
            self.builder
                .store(MemFlags::trusted(), size, base, offset + 8);
        }
        let count = self.builder.iconst(types::I64, parts.len() as i64);
        let call = match file {
            Some(file) => self.builder.call(
                self.runtime[RuntimeFn::FileWritePartsTry],
                &[file, base, count],
            ),
            None => self
                .builder
                .call(self.runtime[RuntimeFn::FormatParts], &[base, count]),
        };
        self.release_view_arguments(owners);
        Ok(call.results)
    }

    pub(super) fn format_simple_parts(
        &mut self,
        parts: &[MirFormatPart],
    ) -> Result<Option<ValueRef>, String> {
        if self.debugged || self.freestanding.is_some() || !self.simple_parts(parts) {
            return Ok(None);
        }
        let result = self.call_format_parts(parts, None)?;
        Ok(Some(self.owned_opaque_result(result, Type::named("str"))))
    }

    /// The only instruction between formatting and the write is the
    /// release of its one input string. Consume that release after the
    /// helper has copied the input. Leave the original try and cleanup.
    pub(super) fn write_mixed_format(
        &mut self,
        block: &BasicBlock,
        index: usize,
    ) -> Result<bool, String> {
        let instructions = &block.instructions[index..];
        let [Instruction::Assign {
            target: text,
            value: Rvalue::FormatString { parts },
        }, release @ Instruction::Release { place: part }, Instruction::Assign {
            target: result,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            receiver: Some(receiver @ Operand::Place(_)),
                            ..
                        },
                    args,
                    ..
                },
        }, Instruction::Release { place }, ..] = instructions
        else {
            return Ok(false);
        };
        if text != place
            || !text.starts_with("%t")
            || !self.owns_counted_handle(text)
            || !matches!(args.as_slice(), [MirArg {value: Operand::Place(p), writeback_place: None, ..}] if p == text)
            || !self.simple_parts(parts)
            || !parts
                .iter()
                .filter_map(|p| match p {
                    MirFormatPart::Value(Operand::Place(name)) => Some(name),
                    _ => None,
                })
                .eq([part])
            || self.opens_with_try_write(&instructions[2..]) != Some(RuntimeFn::FileWriteAllTry)
        {
            return Ok(false);
        }
        let receiver = self.load_operand(receiver)?;
        let file = self.ensure_opaque(receiver)?.values[0];
        let failure = self.call_format_parts(parts, Some(file))?[0];
        self.release_all_temporary_owned();
        self.compile_instruction(&block.label, index + 1, release)?;
        self.pending_try_write = Some((result.clone(), failure));
        Ok(true)
    }
}
