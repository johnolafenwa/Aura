//! Wide integers in a call frame occupy two words, low word first.
//! Reuse the plain-record calling convention for returns, fields and loans.
//!
//! A freestanding program keeps them that way everywhere and reports a
//! failure through its trap hook. A program with the runtime boxes one where
//! a container, a boxed instance, or a runtime helper takes it, as it boxes
//! any other scalar. Its failures box the operands on a cold path and run the
//! runtime's own operation, which refuses them with the same diagnostic the
//! interpreter gives. Division, which is long everywhere, is a word helper.
use super::*;
use aura_core::integer_bits::BitMethod;

pub(crate) const SYMBOL: &str = "aura.systems.integer128";

pub(super) fn install_layouts(module: &mut MirModule) {
    module.classes.extend(layouts());
}

/// The two records that stand for the wide integers.
pub(super) fn layouts() -> [MirClass; 2] {
    ["int128", "uint128"].map(|name| MirClass {
        c_layout: None,
        name: name.into(),
        type_params: Vec::new(),
        fields: ["low", "high"]
            .map(|field| crate::mir::MirClassField {
                name: field.into(),
                ty: Type::named("uint64"),
            })
            .to_vec(),
        methods: Vec::new(),
        copy: true,
    })
}

/// The operation a program with the runtime repeats on boxes when its words
/// say it fails.
#[derive(Clone, Copy)]
enum WideFailure<'a> {
    Binary(BinaryOp, &'a ValueRef, &'a ValueRef),
    Unary(UnaryOp, &'a ValueRef),
    Cast(&'a ValueRef, &'a DirectType),
    Bits(BitMethod, &'a ValueRef, Val),
    Abs(&'a ValueRef),
    /// A method such as `wrapping_shl`, whose count is out of range.
    Width(ScalarOp, &'a ValueRef, &'a ValueRef),
}

pub(super) fn signed(ty: &DirectType) -> Option<bool> {
    match ty {
        DirectType::PlainClass(class) if class.class_name == "int128" => Some(true),
        DirectType::PlainClass(class) if class.class_name == "uint128" => Some(false),
        _ => None,
    }
}

impl FunctionCompiler<'_> {
    pub(super) fn systems_call_span(&self) -> Option<Span> {
        self.builder
            .source_location()
            .map(|(line, column)| Span::new(line as usize, column as usize))
    }

    pub(super) fn wide_math(
        &mut self,
        op: FunctionOp,
        args: &[MirArg],
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(ty) = args
            .iter()
            .filter_map(|arg| match &arg.value {
                Operand::Place(place) | Operand::MovePlace(place) => self.type_of_place(place).ok(),
                _ => None,
            })
            .find(|ty| signed(ty).is_some())
        else {
            return Ok(None);
        };
        if !matches!(op, FunctionOp::Abs | FunctionOp::Min | FunctionOp::Max) {
            return Ok(None);
        }
        let left = self.load_operand_for_target(&args[0].value, &ty)?;
        let lhs = self.wide_words(&left)?;
        let is_signed = signed(&ty).unwrap();
        let values = match op {
            FunctionOp::Abs => {
                self.wide_operation(27, is_signed, lhs, lhs, None, Some(WideFailure::Abs(&left)))?
            }
            _ => {
                let right = self.load_operand_for_target(&args[1].value, &ty)?;
                let rhs = self.wide_words(&right)?;
                let cmp = self.wide_operation(
                    if op == FunctionOp::Min { 19 } else { 21 },
                    is_signed,
                    lhs,
                    rhs,
                    None,
                    None,
                )?[0];
                vec![
                    self.builder.select(cmp, lhs[0], rhs[0]),
                    self.builder.select(cmp, lhs[1], rhs[1]),
                ]
            }
        };
        Ok(Some(ValueRef { values, ty }))
    }

    pub(super) fn wide_literal(&mut self, bits: u128, ty: &DirectType) -> ValueRef {
        let low = self.builder.iconst(types::I64, bits as i64);
        let high = self.builder.iconst(types::I64, (bits >> 64) as i64);
        ValueRef {
            values: vec![low, high],
            ty: ty.clone(),
        }
    }

    fn wide_words(&mut self, value: &ValueRef) -> std::result::Result<[Val; 2], String> {
        match value.values.as_slice() {
            [low, high] if signed(&value.ty).is_some() => Ok([*low, *high]),
            [low] if value.ty.scalar_kind().is_some_and(|kind| kind.is_integer()) => {
                let high = if value
                    .ty
                    .scalar_kind()
                    .expect("integer")
                    .is_unsigned_integer()
                {
                    self.builder.iconst(types::I64, 0)
                } else {
                    let shift = self.builder.iconst(types::I64, 63);
                    self.builder.sshr(*low, shift)
                };
                Ok([*low, high])
            }
            _ => Err(format!("expected an inline integer, found {:?}", value.ty)),
        }
    }

    fn check_wide_trap(
        &mut self,
        code: Val,
        span: Option<Span>,
        failure: WideFailure<'_>,
    ) -> std::result::Result<(), String> {
        let fail = self.builder.create_block();
        let okay = self.builder.create_block();
        self.builder.brif(code, fail, &[], okay, &[]);
        self.builder.switch_to_block(fail);
        self.builder.seal_block(fail);
        self.builder.set_cold_block(fail);
        if self.freestanding.is_some() {
            let (line, column) = self.span_values(span.or_else(|| self.systems_call_span()));
            self.call_trap_hook_with(code, line, column);
        } else {
            // The boxes live on this path alone, which does not return.
            let owned = self.layout_scratch.clone();
            self.push_frameless_frame();
            self.repeat_wide_failure(failure, span)?;
            self.layout_scratch = owned;
        }
        self.builder.trap(TrapCode::IntegerOverflow);
        self.builder.switch_to_block(okay);
        self.builder.seal_block(okay);
        Ok(())
    }

    /// Runs the runtime's boxed form of an operation that fails.
    fn repeat_wide_failure(
        &mut self,
        failure: WideFailure<'_>,
        span: Option<Span>,
    ) -> std::result::Result<(), String> {
        let (line, column) = self.span_values(span);
        match failure {
            // The boxed operation can answer with an integer outside the
            // type, which the cast to it refuses.
            WideFailure::Binary(op, left, right) => {
                let result = self.wide_boxed_binary(op, left, right, span)?;
                self.wide_boxed_cast(&result, &left.ty, span)?;
            }
            WideFailure::Unary(op, operand) => {
                let value = self.ensure_opaque(operand.clone())?;
                let opcode = i64::from(op == UnaryOp::BitNot) * 2;
                let opcode = self.builder.iconst(types::I64, opcode);
                let call = self.builder.call(
                    self.runtime[RuntimeFn::UnaryValue],
                    &[opcode, value.values[0], line, column],
                );
                let result = self.owned_opaque_result(call.results, Type::named("Unknown"));
                self.wide_boxed_cast(&result, &operand.ty, span)?;
            }
            WideFailure::Cast(value, target) => {
                self.wide_boxed_cast(value, target, span)?;
            }
            WideFailure::Bits(method, object, count) => {
                let object = self.ensure_opaque(object.clone())?;
                let opcode = self.builder.iconst(types::I64, method as i64);
                self.builder.call(
                    self.runtime[RuntimeFn::IntegerBits],
                    &[object.values[0], count, opcode],
                );
            }
            WideFailure::Width(op, left, right) => {
                let left = self.ensure_opaque(left.clone())?;
                let right = self.ensure_opaque(right.clone())?;
                let call = RuntimeOp::Scalar(op).runtime_call();
                let mut words = vec![left.values[0], right.values[0]];
                self.push_runtime_call_words(call, &mut words);
                self.builder.call(self.runtime[call.function], &words);
            }
            WideFailure::Abs(operand) => {
                let value = self.ensure_opaque(operand.clone())?;
                let call = self
                    .builder
                    .call(self.runtime[RuntimeFn::AbsValue], &[value.values[0]]);
                let result = self.owned_opaque_result(call.results, Type::named("Unknown"));
                self.wide_boxed_cast(&result, &operand.ty, span)?;
            }
        }
        Ok(())
    }

    /// `value as target` by the runtime's boxed cast, as a box.
    fn wide_boxed_cast(
        &mut self,
        value: &ValueRef,
        target: &DirectType,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let value = self.ensure_opaque(value.clone())?;
        let target = direct_type_to_type(target);
        let (name, length) = self.string_constant(target.to_string().as_bytes())?;
        let (line, column) = self.span_values(span);
        let call = self.builder.call(
            self.runtime[RuntimeFn::CastValue],
            &[value.values[0], name, length, line, column],
        );
        Ok(self.owned_opaque_result(call.results, target))
    }

    /// `left op right` by the runtime's boxed operation, as a box.
    fn wide_boxed_binary(
        &mut self,
        op: BinaryOp,
        left: &ValueRef,
        right: &ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let left = self.ensure_opaque(left.clone())?;
        let right = self.ensure_opaque(right.clone())?;
        let opcode = self.builder.iconst(types::I64, Self::binary_opcode(op));
        let width = self.builder.iconst(types::I64, 0);
        let (line, column) = self.span_values(span);
        let call = self.builder.call(
            self.runtime[RuntimeFn::BinaryValue],
            &[opcode, left.values[0], right.values[0], width, line, column],
        );
        Ok(self.owned_opaque_result(call.results, Type::named("Unknown")))
    }

    /// Boxes the wide integer `value` for the runtime.
    pub(super) fn box_wide(&mut self, value: &ValueRef) -> ValueRef {
        let sign = signed(&value.ty).expect("a wide integer");
        let sign = self.builder.iconst(types::I64, i64::from(sign));
        let call = self.builder.call(
            self.runtime[RuntimeFn::BoxWide],
            &[value.values[0], value.values[1], sign],
        );
        self.owned_opaque_result(call.results, direct_type_to_type(&value.ty))
    }

    /// The words of the wide integer of type `target` in the box `value`.
    pub(super) fn unbox_wide(&mut self, value: Val, target: &DirectType) -> ValueRef {
        let sign = signed(target).expect("a wide integer");
        let sign = self.builder.iconst(types::I64, i64::from(sign));
        let slot = self.builder.create_sized_stack_slot(16, 3);
        let out = self.builder.stack_addr(types::I64, slot, 0);
        self.builder
            .call(self.runtime[RuntimeFn::UnboxWide], &[value, sign, out]);
        self.wide_slot_words(out, target)
    }

    fn wide_slot_words(&mut self, out: Val, ty: &DirectType) -> ValueRef {
        let values = [0, 8]
            .map(|offset| {
                self.builder
                    .load(types::I64, MemFlags::trusted(), out, offset)
            })
            .to_vec();
        ValueRef {
            values,
            ty: ty.clone(),
        }
    }

    /// `//` or `%` by the runtime's word helper, which answers whether the
    /// quotient exists.
    fn wide_division(
        &mut self,
        op: BinaryOp,
        left: &ValueRef,
        right: &ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let sign = signed(&left.ty).expect("a wide integer");
        let mode = i64::from(sign) | i64::from(op == BinaryOp::Mod) << 1;
        let mode = self.builder.iconst(types::I64, mode);
        let slot = self.builder.create_sized_stack_slot(16, 3);
        let out = self.builder.stack_addr(types::I64, slot, 0);
        let call = self.builder.call(
            self.runtime[RuntimeFn::WideDivide],
            &[
                left.values[0],
                left.values[1],
                right.values[0],
                right.values[1],
                mode,
                out,
            ],
        );
        self.check_wide_trap(call.results[0], span, WideFailure::Binary(op, left, right))?;
        Ok(self.wide_slot_words(out, &left.ty))
    }

    fn wide_operation(
        &mut self,
        opcode: i64,
        is_signed: bool,
        lhs: [Val; 2],
        rhs: [Val; 2],
        span: Option<Span>,
        failure: Option<WideFailure<'_>>,
    ) -> std::result::Result<Vec<Val>, String> {
        let mut signature = Signature::new(CallConv::Aura);
        signature.params = vec![types::I64; 6];
        signature.returns = vec![types::I64; 3];
        let handle = self
            .builder
            .module()
            .declare_function(SYMBOL, Linkage::Import, &signature)?;
        let callee = self.builder.import_function(handle);
        let op = self.builder.iconst(types::I64, opcode);
        let sign = self.builder.iconst(types::I64, i64::from(is_signed));
        let result = self
            .builder
            .call(callee, &[op, sign, lhs[0], lhs[1], rhs[0], rhs[1]])
            .results;
        if let Some(failure) = failure {
            self.check_wide_trap(result[2], span, failure)?;
        }
        Ok(result[..2].to_vec())
    }

    pub(super) fn wide_binary(
        &mut self,
        op: BinaryOp,
        left: ValueRef,
        right: ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let ty = if signed(&left.ty).is_some() {
            left.ty.clone()
        } else {
            right.ty.clone()
        };
        let sign = signed(&ty).expect("inline wide operand");
        let (left, right) = if self.freestanding.is_some() {
            (left, right)
        } else {
            // MIR can hand over a literal it kept as `int64`, or a box.
            let left = self.coerce_value_at(left, &ty, span)?;
            let right = self.coerce_value_at(right, &ty, span)?;
            match op {
                BinaryOp::FloorDiv | BinaryOp::Mod => {
                    return self.wide_division(op, &left, &right, span)
                }
                BinaryOp::Div | BinaryOp::Pow => {
                    let result = self.wide_boxed_binary(op, &left, &right, span)?;
                    return self.coerce_value_at(result, &ty, span);
                }
                _ => (left, right),
            }
        };
        let opcode = match op {
            BinaryOp::Add => 0,
            BinaryOp::Sub => 1,
            BinaryOp::Mul => 2,
            BinaryOp::Div => 22,
            BinaryOp::FloorDiv => 3,
            BinaryOp::Mod => 4,
            BinaryOp::BitAnd => 5,
            BinaryOp::BitOr => 6,
            BinaryOp::BitXor => 7,
            BinaryOp::Shl => 8,
            BinaryOp::Shr => 9,
            BinaryOp::Eq => 16,
            BinaryOp::NotEq => 17,
            BinaryOp::Less => 18,
            BinaryOp::LessEq => 19,
            BinaryOp::Greater => 20,
            BinaryOp::GreaterEq => 21,
            _ => return Err(format!("unsupported wide integer operator {op:?}")),
        };
        let lhs = self.wide_words(&left)?;
        let rhs = self.wide_words(&right)?;
        let checked = !is_comparison_op(op)
            && !matches!(op, BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor);
        let failure = checked.then_some(WideFailure::Binary(op, &left, &right));
        let mut values = self.wide_operation(opcode, sign, lhs, rhs, span, failure)?;
        if is_comparison_op(op) {
            values.truncate(1);
            Ok(ValueRef {
                values,
                ty: DirectType::Scalar(ScalarKind::Bool),
            })
        } else {
            Ok(ValueRef { values, ty })
        }
    }

    /// The `wrapping_` or `saturating_` method `op` of the wide integer
    /// `left`.
    pub(super) fn wide_width_method(
        &mut self,
        op: ScalarOp,
        left: &ValueRef,
        right: &ValueRef,
    ) -> std::result::Result<ValueRef, String> {
        let opcode = match op {
            ScalarOp::WrappingAdd => 28,
            ScalarOp::WrappingSub => 29,
            ScalarOp::WrappingMul => 30,
            ScalarOp::SaturatingAdd => 31,
            ScalarOp::SaturatingSub => 32,
            ScalarOp::SaturatingMul => 33,
            ScalarOp::WrappingShl => 34,
            ScalarOp::SaturatingShl => 35,
            // No bit a right shift drops counts as overflow.
            ScalarOp::WrappingShr | ScalarOp::SaturatingShr => 9,
            _ => return Err(format!("`{op:?}` is no width method")),
        };
        // Only a shift can fail, by its count.
        let failure = matches!(
            op,
            ScalarOp::WrappingShl
                | ScalarOp::WrappingShr
                | ScalarOp::SaturatingShl
                | ScalarOp::SaturatingShr
        )
        .then_some(WideFailure::Width(op, left, right));
        let sign = signed(&left.ty).ok_or("a width method needs a wide integer")?;
        let lhs = self.wide_words(left)?;
        let rhs = self.wide_words(right)?;
        let values = self.wide_operation(opcode, sign, lhs, rhs, None, failure)?;
        Ok(ValueRef {
            values,
            ty: left.ty.clone(),
        })
    }

    pub(super) fn wide_unary(
        &mut self,
        op: UnaryOp,
        value: ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let (other, opcode, checked) = match op {
            UnaryOp::Neg => (0, 1, true),
            UnaryOp::BitNot => (u128::MAX, 7, false),
            _ => return Err("invalid wide integer unary operation".into()),
        };
        let constant = self.wide_literal(other, &value.ty);
        let lhs = self.wide_words(&constant)?;
        let rhs = self.wide_words(&value)?;
        let sign = signed(&value.ty).expect("inline wide operand");
        let failure = checked.then_some(WideFailure::Unary(op, &value));
        let values = self.wide_operation(opcode, sign, lhs, rhs, span, failure)?;
        Ok(ValueRef {
            values,
            ty: value.ty,
        })
    }

    pub(super) fn wide_bit_method(
        &mut self,
        method: BitMethod,
        object: ValueRef,
        count: Val,
    ) -> std::result::Result<ValueRef, String> {
        let shift = self.builder.iconst(types::I64, 63);
        let high = self.builder.sshr(count, shift);
        let lhs = self.wide_words(&object)?;
        let mut values = self.wide_operation(
            10 + method as i64,
            signed(&object.ty).unwrap(),
            lhs,
            [count, high],
            None,
            Some(WideFailure::Bits(method, &object, count)),
        )?;
        let ty = if method.counts() {
            values.truncate(1);
            DirectType::Scalar(ScalarKind::Int64)
        } else {
            object.ty
        };
        Ok(ValueRef { values, ty })
    }

    pub(super) fn wide_float(
        &mut self,
        value: &ValueRef,
        kind: ScalarKind,
        exact: bool,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let opcode = if !exact {
            26
        } else if kind == ScalarKind::Float32 {
            25
        } else {
            24
        };
        let words = self.wide_words(value)?;
        let zero = self.builder.iconst(types::I64, 0);
        let target = DirectType::Scalar(kind);
        let failure = exact.then_some(WideFailure::Cast(value, &target));
        let sign = signed(&value.ty).unwrap();
        let bits = self.wide_operation(opcode, sign, words, [zero; 2], span, failure)?;
        let float = self.builder.bitcast(types::F64, bits[0]);
        Ok(ValueRef {
            values: vec![float],
            ty: target,
        })
    }

    pub(super) fn wide_cast(
        &mut self,
        value: ValueRef,
        target: &DirectType,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        if let DirectType::Opaque(_) = value.ty {
            let boxed = self.wide_boxed_cast(&value, target, span)?;
            return self.coerce_value_at(boxed, target, span);
        }
        if value.ty.scalar_kind().is_some_and(|k| k.is_float()) {
            let bits = self.builder.bitcast(types::I64, value.values[0]);
            let zero = self.builder.iconst(types::I64, 0);
            let failure = Some(WideFailure::Cast(&value, target));
            let sign = signed(target).unwrap();
            let values = self.wide_operation(23, sign, [bits, zero], [zero; 2], span, failure)?;
            return Ok(ValueRef {
                values,
                ty: target.clone(),
            });
        }
        if let Some(kind) = target.scalar_kind().filter(|k| k.is_float()) {
            return self.wide_float(&value, kind, true, span);
        }
        let words = self.wide_words(&value)?;
        let sign = signed(&value.ty).unwrap_or_else(|| {
            value
                .ty
                .scalar_kind()
                .is_some_and(|k| !k.is_unsigned_integer())
        });
        let zero = self.builder.iconst(types::I64, 0);
        let bad = if let Some(target_sign) = signed(target) {
            if sign == target_sign {
                None
            } else {
                Some(self.builder.icmp_imm(IntCC::SignedLessThan, words[1], 0))
            }
        } else {
            let kind = target
                .scalar_kind()
                .ok_or("invalid wide integer cast target")?;
            let width = kind.integer_bits().ok_or("expected integer cast target")?;
            let back = if kind.is_unsigned_integer() {
                zero
            } else {
                let shift = self.builder.iconst(types::I64, 63);
                self.builder.sshr(words[0], shift)
            };
            let mut bad = self.builder.icmp(IntCC::NotEqual, words[1], back);
            if !sign && !kind.is_unsigned_integer() {
                let negative = self.builder.icmp_imm(IntCC::SignedLessThan, words[0], 0);
                bad = self.builder.bor(bad, negative);
            }
            if width < 64 {
                let shift = self.builder.iconst(types::I64, i64::from(64 - width));
                let low = self.builder.ishl(words[0], shift);
                let back = if kind.is_unsigned_integer() {
                    self.builder.ushr(low, shift)
                } else {
                    self.builder.sshr(low, shift)
                };
                let narrow = self.builder.icmp(IntCC::NotEqual, back, words[0]);
                bad = self.builder.bor(bad, narrow);
            }
            Some(bad)
        };
        if let Some(bad) = bad {
            let trap = self.builder.iconst(types::I64, freestanding::TRAP_CAST);
            let code = self.builder.select(bad, trap, zero);
            self.check_wide_trap(code, span, WideFailure::Cast(&value, target))?;
        }
        let values = if signed(target).is_some() {
            words.to_vec()
        } else {
            vec![words[0]]
        };
        Ok(ValueRef {
            values,
            ty: target.clone(),
        })
    }
}
