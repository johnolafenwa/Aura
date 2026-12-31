//! The `wrapping_*` and `saturating_*` methods of integers of 64 bits or
//! fewer, computed in place.
//!
//! A narrow integer's word holds its exact value. Its sums, differences
//! and products are computed in that 64-bit word and then wrapped or
//! clamped to its width. A product of two 32-bit values fits 64 bits: as a
//! signed word for `int32`, and as an unsigned one for `uint32`.
//!
//! A shift whose count is out of range takes the runtime operation, which
//! reports it. The 128-bit integers compute theirs in `freestanding_i128.ll`.

use super::*;

impl FunctionCompiler<'_> {
    /// `left op right` for two integers of `kind`, or `None` when `op` is
    /// no width operation or `kind` is no integer.
    pub(super) fn compile_width_operation(
        &mut self,
        kind: ScalarKind,
        op: ScalarOp,
        left: Val,
        right: Val,
    ) -> std::result::Result<Option<Val>, String> {
        let Some(bits) = kind.integer_bits() else {
            return Ok(None);
        };
        let unsigned = kind.is_unsigned_integer();
        Ok(Some(match op {
            ScalarOp::WrappingAdd => {
                let sum = self.builder.iadd(left, right);
                self.wrap_to_width(sum, bits, unsigned)
            }
            ScalarOp::WrappingSub => {
                let difference = self.builder.isub(left, right);
                self.wrap_to_width(difference, bits, unsigned)
            }
            ScalarOp::WrappingMul => {
                let product = self.builder.imul(left, right);
                self.wrap_to_width(product, bits, unsigned)
            }
            ScalarOp::SaturatingAdd | ScalarOp::SaturatingSub | ScalarOp::SaturatingMul => {
                if unsigned && op == ScalarOp::SaturatingSub {
                    let below = self.builder.icmp(IntCC::UnsignedLessThan, left, right);
                    let difference = self.builder.isub(left, right);
                    let zero = self.builder.iconst(types::I64, 0);
                    self.builder.select(below, zero, difference)
                } else if let Some((min, max)) = kind.narrow_range() {
                    let exact = match op {
                        ScalarOp::SaturatingAdd => self.builder.iadd(left, right),
                        ScalarOp::SaturatingSub => self.builder.isub(left, right),
                        _ => self.builder.imul(left, right),
                    };
                    self.clamp_to_range(exact, min, max)
                } else {
                    self.saturate_wide(op, unsigned, left, right)
                }
            }
            ScalarOp::WrappingShl
            | ScalarOp::WrappingShr
            | ScalarOp::SaturatingShl
            | ScalarOp::SaturatingShr => self.compile_width_shift(kind, op, left, right)?,
            _ => return Ok(None),
        }))
    }

    /// The low `bits` bits of `value`, as an integer of that width.
    fn wrap_to_width(&mut self, value: Val, bits: u32, unsigned: bool) -> Val {
        if bits == 64 {
            return value;
        }
        if unsigned {
            return self.builder.band_imm(value, (1i64 << bits) - 1);
        }
        let unused = self.builder.iconst(types::I64, i64::from(64 - bits));
        let raised = self.builder.ishl(value, unused);
        self.builder.sshr(raised, unused)
    }

    /// `value`, an exact result, or the end of `min..=max` it lies past. A
    /// range from 0 belongs to an unsigned kind, whose sums, products and
    /// shifts are never negative but may fill all 64 bits.
    fn clamp_to_range(&mut self, value: Val, min: i64, max: i64) -> Val {
        let highest = self.builder.iconst(types::I64, max);
        if min == 0 {
            let above = self
                .builder
                .icmp(IntCC::UnsignedGreaterThan, value, highest);
            return self.builder.select(above, highest, value);
        }
        let above = self.builder.icmp(IntCC::SignedGreaterThan, value, highest);
        let value = self.builder.select(above, highest, value);
        let lowest = self.builder.iconst(types::I64, min);
        let below = self.builder.icmp(IntCC::SignedLessThan, value, lowest);
        self.builder.select(below, lowest, value)
    }

    /// The end of the 64-bit range that has the sign of `sign`, or the
    /// largest `uint64`.
    fn wide_limit(&mut self, unsigned: bool, sign: Val) -> Val {
        if unsigned {
            return self.builder.iconst(types::I64, -1);
        }
        let negative = self.builder.icmp_imm(IntCC::SignedLessThan, sign, 0);
        let min = self.builder.iconst(types::I64, i64::MIN);
        let max = self.builder.iconst(types::I64, i64::MAX);
        self.builder.select(negative, min, max)
    }

    /// A saturating sum, difference or product of two 64-bit integers. An
    /// unsigned difference is not one of them.
    fn saturate_wide(&mut self, op: ScalarOp, unsigned: bool, left: Val, right: Val) -> Val {
        let (result, overflow) = match (op, unsigned) {
            (ScalarOp::SaturatingAdd, false) => self.builder.sadd_overflow(left, right),
            (ScalarOp::SaturatingAdd, true) => self.builder.uadd_overflow(left, right),
            (ScalarOp::SaturatingSub, _) => self.builder.ssub_overflow(left, right),
            (_, false) => self.builder.smul_overflow(left, right),
            (_, true) => self.builder.umul_overflow(left, right),
        };
        let sign = if op == ScalarOp::SaturatingMul && !unsigned {
            self.builder.bxor(left, right)
        } else {
            left
        };
        let limit = self.wide_limit(unsigned, sign);
        self.builder.select(overflow, limit, result)
    }

    fn compile_width_shift(
        &mut self,
        kind: ScalarKind,
        op: ScalarOp,
        value: Val,
        count: Val,
    ) -> std::result::Result<Val, String> {
        let bits = kind.integer_bits().expect("an integer has a width");
        let unsigned = kind.is_unsigned_integer();
        let in_range = self
            .builder
            .icmp_imm(IntCC::UnsignedLessThan, count, i64::from(bits));
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.set_cold_block(slow_block);
        self.builder
            .brif(in_range, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let shifted = match op {
            ScalarOp::WrappingShr | ScalarOp::SaturatingShr if unsigned => {
                self.builder.ushr(value, count)
            }
            ScalarOp::WrappingShr | ScalarOp::SaturatingShr => self.builder.sshr(value, count),
            ScalarOp::WrappingShl => {
                let shifted = self.builder.ishl(value, count);
                self.wrap_to_width(shifted, bits, unsigned)
            }
            _ => {
                let shifted = self.builder.ishl(value, count);
                match kind.narrow_range() {
                    // A narrow value shifted by less than its width is
                    // exact in 64 bits.
                    Some((min, max)) => self.clamp_to_range(shifted, min, max),
                    // Shifting back gives the value again when no bit was
                    // lost.
                    None => {
                        let back = if unsigned {
                            self.builder.ushr(shifted, count)
                        } else {
                            self.builder.sshr(shifted, count)
                        };
                        let kept = self.builder.icmp(IntCC::Equal, back, value);
                        let limit = self.wide_limit(unsigned, value);
                        self.builder.select(kept, shifted, limit)
                    }
                }
            }
        };
        self.builder.jump(join_block, &[shifted]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        if self.freestanding.is_some() {
            let (line, column) = self.span_values(self.systems_call_span());
            let code = self.builder.iconst(types::I64, freestanding::TRAP_SHIFT);
            self.call_trap_hook_with(code, line, column);
            self.builder.trap(TrapCode::IntegerOverflow);
        } else {
            let ty = DirectType::Scalar(kind);
            let caller_owned = self.layout_scratch.clone();
            let operand = |value| ValueRef {
                values: vec![value],
                ty: ty.clone(),
            };
            let left = self.ensure_opaque(operand(value))?;
            let right = self.ensure_opaque(operand(count))?;
            let call = RuntimeOp::Scalar(op).runtime_call();
            let mut words = vec![left.values[0], right.values[0]];
            self.push_runtime_call_words(call, &mut words);
            let results = self.runtime_call_results(self.runtime[call.function], &words);
            let boxed = self.owned_opaque_result(results, direct_type_to_type(&ty));
            let slow = self.coerce_value(boxed, &ty)?;
            self.release_temporary_owned_since(&caller_owned);
            self.layout_scratch = caller_owned;
            self.builder.jump(join_block, &[slow.values[0]]);
        }

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(self.builder.block_params(join_block)[0])
    }
}
