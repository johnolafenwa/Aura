//! Pass already evaluated text and integers to one f-string builder.
//! Each pair holds a pointer and byte length, or an int64 and -1.
//! No code that evaluates an interpolation moves across the call.

use super::*;

enum Destination {
    String,
    File(Val),
    Concat {
        ptr: Val,
        len: Val,
        span: Span,
    },
    Join {
        builder: Val,
        state: Val,
        separator: Val,
        size: Val,
    },
}

/// A private format can cross the releases of its own inputs. No
/// other cleanup may run between the format and its consumer.
fn input_releases(parts: &[MirFormatPart], rest: &[Instruction]) -> Option<usize> {
    let mut releases = 0;
    for part in parts {
        if let MirFormatPart::Value(Operand::Place(name)) = part {
            if !matches!(rest.get(releases), Some(Instruction::Release { place }) if place == name)
            {
                return None;
            }
            releases += 1;
        }
    }
    Some(releases)
}

impl FunctionCompiler<'_> {
    /// Limit the table to 256 bytes. A single short number already
    /// has its own fast path. Keep dynamic formatting on the usual path.
    fn simple_parts(&self, parts: &[MirFormatPart]) -> bool {
        if !(3..=16).contains(&parts.len()) {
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
        // Three or more text values can share the same builder as a
        // mixed row. One or two values still use their shorter paths.
        (numbers >= 2 && parts.len() >= 4) || (numbers == 0 && temporaries.len() >= 3)
    }

    /// Only called after checking every part. A retained view stays
    /// live until the runtime has copied all of its bytes.
    fn call_format_parts(
        &mut self,
        parts: &[MirFormatPart],
        destination: Destination,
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
        let call = match destination {
            Destination::Concat { ptr, len, span } => {
                let (line, column) = self.span_values(Some(span));
                self.builder.call(
                    self.runtime[RuntimeFn::ConcatFormatParts],
                    &[ptr, len, base, count, line, column],
                )
            }
            Destination::Join {
                builder,
                state,
                separator,
                size,
            } => self.builder.call(
                self.runtime[RuntimeFn::JoinPushParts],
                &[builder, state, separator, size, base, count],
            ),
            Destination::File(file) => self.builder.call(
                self.runtime[RuntimeFn::FileWritePartsTry],
                &[file, base, count],
            ),
            Destination::String => self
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
        let result = self.call_format_parts(parts, Destination::String)?;
        Ok(Some(self.owned_opaque_result(result, Type::named("str"))))
    }

    /// Finish the formatted right side of `left + f"..."` in scratch
    /// space. Both operands have already been evaluated. Only the result
    /// of the addition escapes. Its size check keeps the binary span.
    pub(super) fn concat_mixed_format(
        &mut self,
        references: &durations::References<'_>,
        block: &BasicBlock,
        index: usize,
    ) -> Result<Option<usize>, String> {
        let [Instruction::Assign {
            target: suffix,
            value: Rvalue::FormatString { parts },
        }, rest @ ..] = &block.instructions[index..]
        else {
            return Ok(None);
        };
        if self.deferred_element_retain.is_some() || parts.len() < 3 {
            return Ok(None);
        }
        let Some(releases) = input_releases(parts, rest) else {
            return Ok(None);
        };
        let [Instruction::Assign {
            target,
            value:
                Rvalue::Binary {
                    op: BinaryOp::Add,
                    left: Operand::Place(left),
                    right: Operand::Place(right),
                    span,
                    ..
                },
        }, Instruction::Release { place: drop_left }, Instruction::Release { place: drop_right }, ..] =
            &rest[releases..]
        else {
            return Ok(None);
        };
        // The right side occurs in its definition, this addition and
        // its release. A borrowed place or another use needs the box.
        if right != suffix
            || drop_right != suffix
            || left != drop_left
            || left == suffix
            || target == left
            || target == suffix
            || ![left, suffix, target].into_iter().all(|place| {
                place.starts_with("%t")
                    && self.owns_str_temporary(place)
                    && self.owns_counted_handle(place)
            })
            || self.deferred_str_copies.contains_key(left)
            || self.spliced_formats.contains_key(left)
            || references.count(suffix) != 3
            || !self.simple_parts(parts)
        {
            return Ok(None);
        }
        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let prefix = self.load_root(left)?.values[0];
        let (ptr, len) = self.str_box_words(prefix);
        let result = self.call_format_parts(
            parts,
            Destination::Concat {
                ptr,
                len,
                span: *span,
            },
        )?;
        let value = self.owned_opaque_result(result, Type::named("str"));
        self.store_root(target, value)?;
        self.release_all_temporary_owned();
        for (i, release) in rest[..releases].iter().enumerate() {
            self.compile_instruction(&block.label, index + i + 1, release)?;
        }
        self.compile_instruction(&block.label, index + releases + 2, &rest[releases + 1])?;
        Ok(Some(releases + 3))
    }

    /// An unobserved format moved into a private list can supply its
    /// bytes directly to the join. Match only releases of its own string
    /// inputs. In particular, no call or cleanup can see the builder.
    pub(super) fn join_mixed_format(
        &mut self,
        block: &BasicBlock,
        index: usize,
    ) -> Result<Option<usize>, String> {
        let [Instruction::Assign {
            target: text,
            value: Rvalue::FormatString { parts },
        }, rest @ ..] = &block.instructions[index..]
        else {
            return Ok(None);
        };
        if !text.starts_with("%t") || !self.owns_str_temporary(text) || !self.simple_parts(parts) {
            return Ok(None);
        }
        let Some(releases) = input_releases(parts, rest) else {
            return Ok(None);
        };
        let Some(Instruction::Assign {
            target: result,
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
        }) = rest.get(releases)
        else {
            return Ok(None);
        };
        if list != place
            || !result.starts_with("%t")
            || !matches!(args.as_slice(), [MirArg { value: Operand::MovePlace(moved), writeback_place: None, .. }] if moved == text)
        {
            return Ok(None);
        }
        let Some(joins::Join::Local { separator, status }) = self.private_joins.get(list).cloned()
        else {
            return Ok(None);
        };
        let builder = self.load_root(list)?.values[0];
        let state = self.builder.use_var(status);
        let (separator, size) = self.string_constant(separator.as_bytes())?;
        let next = self.call_format_parts(
            parts,
            Destination::Join {
                builder,
                state,
                separator,
                size,
            },
        )?[0];
        self.builder.def_var(status, next);
        self.release_all_temporary_owned();
        for (i, release) in rest[..releases].iter().enumerate() {
            self.compile_instruction(&block.label, index + i + 1, release)?;
        }
        let unit = unit_value(&mut *self.builder);
        self.store_root(result, unit)?;
        Ok(Some(releases + 1))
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
        let failure = self.call_format_parts(parts, Destination::File(file))?[0];
        self.release_all_temporary_owned();
        self.compile_instruction(&block.label, index + 1, release)?;
        self.pending_try_write = Some((result.clone(), failure));
        Ok(true)
    }
}
