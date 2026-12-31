//! Keep short integer f-strings in the caller's frame until their one
//! use by `try file.write_all`. The operands have already been evaluated.
//! A wait, a closed file and the cleanup on error use the normal try path.

use super::*;

impl FunctionCompiler<'_> {
    pub(super) fn write_integer_format(
        &mut self,
        instructions: &[Instruction],
    ) -> Result<bool, String> {
        let [Instruction::Assign {
            target: text,
            value: Rvalue::FormatString { parts },
        }, Instruction::Assign {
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
        // Only skip the formatting temporary's release. The ordinary
        // try-write recognizer accounts for any other releases before try.
        if text != place
            || !text.starts_with("%t")
            || !self.owns_counted_handle(text)
            || !matches!(args.as_slice(), [MirArg {value: Operand::Place(p), writeback_place: None, ..}] if p == text)
            || self.opens_with_try_write(&instructions[1..]) != Some(RuntimeFn::FileWriteAllTry)
        {
            return Ok(false);
        }
        // An int64 needs at most 20 decimal bytes including the sign.
        // Keep the expansion and the frame small, and statically below
        // the string size limit. Leave complex operands on the boxed path.
        let mut size = 0;
        let mut numbers = 0;
        for part in parts {
            match part {
                MirFormatPart::Literal(literal) if literal.len() <= 32 => size += literal.len(),
                MirFormatPart::Int64(Operand::Place(name))
                    if self.variable_types.get(name)
                        == Some(&DirectType::Scalar(ScalarKind::Int64)) =>
                {
                    size += 20;
                    numbers += 1;
                }
                _ => return Ok(false),
            }
            if size > 128 {
                return Ok(false);
            }
        }
        if numbers == 0 {
            return Ok(false);
        }

        // FormatViewI64 accepts a prefix of up to 12 bytes and requires
        // a full 32-byte writable tail, even for the final number.
        let slot = self.builder.create_sized_stack_slot(size as u32 + 12, 3);
        let base = self.builder.stack_addr(types::I64, slot, 0);
        let mut out = base;
        let mut prefix: &[u8] = &[];
        for (i, part) in parts.iter().enumerate() {
            match part {
                MirFormatPart::Literal(text)
                    if text.len() <= 12
                        && matches!(parts.get(i + 1), Some(MirFormatPart::Int64(_))) =>
                {
                    prefix = text.as_bytes();
                }
                MirFormatPart::Literal(text) => {
                    for (i, byte) in text.bytes().enumerate() {
                        let value = self.builder.iconst(types::I8, byte as i64);
                        self.builder
                            .store(MemFlags::trusted(), value, out, i as i32);
                    }
                    out = self.builder.iadd_imm(out, text.len() as i64);
                }
                MirFormatPart::Int64(number) => {
                    let (ptr, len) = self.string_constant(prefix)?;
                    prefix = &[];
                    let value = self.load_operand(number)?.values[0];
                    let written = self
                        .builder
                        .call(
                            self.runtime[RuntimeFn::FormatViewI64],
                            &[out, ptr, len, value],
                        )
                        .results[0];
                    out = self.builder.iadd(out, written);
                }
                _ => unreachable!(),
            }
        }
        let len = self.builder.isub(out, base);
        let receiver = self.load_operand(receiver)?;
        let file = self.ensure_opaque(receiver)?.values[0];
        let failure = self
            .builder
            .call(
                self.runtime[RuntimeFn::FileWriteViewTry],
                &[file, base, len],
            )
            .results[0];
        self.release_all_temporary_owned();
        self.pending_try_write = Some((result.clone(), failure));
        Ok(true)
    }
}
