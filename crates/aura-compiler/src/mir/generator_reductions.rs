//! Lower a direct scalar generator to the consumer's loop. The checker only
//! leaves this form in a reduction when the loop can read its source in place.

use super::*;

/// The first overflowing addition in a sum. Collecting a generator evaluates
/// *all* its expressions before the reduction. A later trap in a filter or
/// element must still take precedence over this overflow.
pub(super) struct DeferredSum {
    left: String,
    right: String,
    ty: Type,
    signed: bool,
}

impl Lowerer<'_> {
    fn reduction_assign(&mut self, target: &str, value: Rvalue) {
        self.emit(Instruction::Assign {
            target: target.to_owned(),
            value,
        });
    }

    pub(super) fn defer_generator_sum(
        &mut self,
        element: &Expr,
        filters: &[Expr],
        ty: &Type,
    ) -> Option<DeferredSum> {
        use crate::integer::IntegerBounds;
        let signed = matches!(
            crate::sema::integer_type_bounds(ty)?,
            IntegerBounds::Signed { .. }
        );
        // A direct load or constant cannot fail while producing later items.
        if filters.is_empty() && matches!(element.kind, ExprKind::Name(_) | ExprKind::Int(_)) {
            return None;
        }
        let left = self.new_typed_temp(ty.clone());
        let right = self.new_typed_temp(ty.clone());
        for place in [&left, &right] {
            self.reduction_assign(place, Rvalue::Use(Operand::Int(0)));
        }
        Some(DeferredSum {
            left,
            right,
            ty: ty.clone(),
            signed,
        })
    }

    /// Keep accumulating in the element width. Adding zero cannot overflow,
    /// so a zero saved right operand means no overflow was seen yet.
    pub(super) fn lower_deferred_sum(
        &mut self,
        sum: &DeferredSum,
        result: &str,
        item: Operand,
        span: Span,
    ) {
        let old = Operand::Place(result.to_owned());
        let next = self.new_typed_temp(sum.ty.clone());
        self.reduction_assign(
            &next,
            Rvalue::Call {
                callee: CallTarget::Member {
                    object: old.clone(),
                    field: "wrapping_add".into(),
                    receiver_place: Some(result.to_owned()),
                    dispatch: None,
                },
                args: vec![MirArg {
                    name: None,
                    value: item.clone(),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            },
        );
        let next = Operand::Place(next);
        let mut binary = |op, left, right, ty: Type| {
            let place = self.new_typed_temp(ty);
            self.reduction_assign(
                &place,
                Rvalue::Binary {
                    op,
                    left,
                    right,
                    span,
                    trap: ArithmeticTrap::None,
                },
            );
            Operand::Place(place)
        };
        let boolean = Type::named("bool");
        let overflow = if sum.signed {
            // Both inputs have a different sign from the result.
            let a = binary(BinaryOp::BitXor, old.clone(), next.clone(), sum.ty.clone());
            let b = binary(BinaryOp::BitXor, item.clone(), next.clone(), sum.ty.clone());
            let bits = binary(BinaryOp::BitAnd, a, b, sum.ty.clone());
            binary(BinaryOp::Less, bits, Operand::Int(0), boolean.clone())
        } else {
            binary(BinaryOp::Less, next.clone(), old.clone(), boolean.clone())
        };
        let check = self.new_block("sum_overflow");
        let save = self.new_block("sum_first_overflow");
        let join = self.new_block("sum_continue");
        self.terminate(Terminator::Branch {
            condition: overflow,
            then_label: self.label(check),
            else_label: self.label(join),
        });
        self.switch_to(check);
        let first = self.new_typed_temp(boolean);
        self.reduction_assign(
            &first,
            Rvalue::Binary {
                op: BinaryOp::Eq,
                left: Operand::Place(sum.right.clone()),
                right: Operand::Int(0),
                span,
                trap: ArithmeticTrap::None,
            },
        );
        self.terminate(Terminator::Branch {
            condition: Operand::Place(first),
            then_label: self.label(save),
            else_label: self.label(join),
        });
        self.switch_to(save);
        self.reduction_assign(&sum.left, Rvalue::Use(old));
        self.reduction_assign(&sum.right, Rvalue::Use(item));
        self.terminate(Terminator::Goto(self.label(join)));
        self.switch_to(join);
        self.reduction_assign(result, Rvalue::Use(next));
    }

    pub(super) fn finish_deferred_sum(&mut self, sum: DeferredSum, span: Span) {
        // Replay the original checked addition for its precise diagnostic,
        // or add zero to zero. This is a normal arithmetic proof obligation.
        let checked = self.new_typed_temp(sum.ty);
        self.reduction_assign(
            &checked,
            Rvalue::Binary {
                op: BinaryOp::Add,
                left: Operand::Place(sum.left),
                right: Operand::Place(sum.right),
                span,
                trap: ArithmeticTrap::None,
            },
        );
    }
}

/// A non-negative polynomial in the loop index has a simple upper bound:
/// evaluate it at the upper bound of the index. Check the arithmetic of
/// the bound itself, including intermediates, in the compiler.
fn maximum(expr: &Expr, index: &str, limit: u128) -> Option<u128> {
    let bound = |e| maximum(e, index, limit);
    let value = match &expr.kind {
        ExprKind::Int(n) => *n,
        ExprKind::Name(name) if name == index => limit,
        ExprKind::Group(e) => return bound(e),
        ExprKind::Binary {
            op: BinaryOp::Add,
            left,
            right,
        } => bound(left)?.checked_add(bound(right)?)?,
        ExprKind::Binary {
            op: BinaryOp::Mul,
            left,
            right,
        } => bound(left)?.checked_mul(bound(right)?)?,
        _ => return None,
    };
    (value <= i64::MAX as u128).then_some(value)
}

impl Lowerer<'_> {
    /// An entry check of `n <= constant` keeps holding for a shared int64
    /// parameter. Ignore alternatives, mutable parameters and erased clauses.
    pub(super) fn record_range_limits(&mut self, function: &crate::ast::FunctionDecl) {
        use crate::ast::{ContractKind, ParamMode};
        fn record(lowerer: &mut Lowerer<'_>, function: &crate::ast::FunctionDecl, expr: &Expr) {
            match &expr.kind {
                ExprKind::Group(inner) => record(lowerer, function, inner),
                ExprKind::Binary {
                    op: BinaryOp::And,
                    left,
                    right,
                } => {
                    record(lowerer, function, left);
                    record(lowerer, function, right);
                }
                ExprKind::Binary {
                    op: BinaryOp::LessEq | BinaryOp::Less,
                    left,
                    right,
                } => {
                    let (ExprKind::Name(name), ExprKind::Int(n)) = (&left.kind, &right.kind) else {
                        return;
                    };
                    if *n <= i64::MAX as u128
                        && lowerer.local_types.get(name) == Some(&Type::named("int64"))
                        && function
                            .params
                            .iter()
                            .any(|p| p.name == *name && p.mode == ParamMode::Default)
                    {
                        lowerer
                            .range_limits
                            .entry(name.clone())
                            .and_modify(|limit| *limit = (*limit).min(*n))
                            .or_insert(*n);
                    }
                }
                _ => {}
            }
        }
        for clause in &function.contracts {
            if clause.kind == ContractKind::Requires
                && !crate::parser::mentions_ghost(&clause.condition)
            {
                record(self, function, &clause.condition);
            }
        }
    }

    /// For a direct unary call on the loop index, also try the same
    /// polynomial bound on its scalar return. Only the checker-approved
    /// calls in a direct reduction reach here. Compute the bound from the
    /// body, never from an unproved postcondition. The actual call stays
    /// in the loop and the verifier must check the resulting invariant.
    fn generator_item_maximum(&self, element: &Expr, index: &str, limit: u128) -> Option<u128> {
        let ExprKind::Call { callee, args } = &element.kind else {
            return maximum(element, index, limit);
        };
        let ExprKind::Name(name) = &callee.kind else {
            return None;
        };
        let [arg] = args.as_slice() else { return None };
        if !matches!(&arg.value.kind, ExprKind::Name(n) if n == index) {
            return None;
        }
        let function = self.resolve_function_info(name)?;
        if function.signature.params.as_slice() != [Type::named("int64")]
            || function.signature.return_type != Type::named("int64")
        {
            return None;
        }
        let [param] = function.decl.params.as_slice() else {
            return None;
        };
        let [crate::ast::Stmt::Return(ret)] = function.decl.body.as_slice() else {
            return None;
        };
        maximum(ret.value.as_ref()?, &param.name, limit)
    }

    /// When even the largest possible prefix fits, a producer error can
    /// never compete with a sum overflow. Use a normal checked addition
    /// and offer the corresponding invariant to the ordinary loop checker.
    /// Each filter can only reduce the upper bound.
    pub(super) fn generator_sum_invariant(
        &self,
        clause: &ComprehensionClause,
        element: &Expr,
        ty: &Type,
        result: &str,
        span: Span,
    ) -> Option<crate::ast::ContractClause> {
        use crate::ast::{ContractClause, ContractKind};
        if *ty != Type::named("int64") {
            return None;
        }
        let BindingTarget::Name { name: index, .. } = &clause.target else {
            return None;
        };
        let ExprKind::Call { args, .. } = &clause.iterable.kind else {
            return None;
        };
        let [stop] = args.as_slice() else { return None };
        let limit = match &stop.value.kind {
            ExprKind::Int(n) if *n <= i64::MAX as u128 => *n,
            ExprKind::Name(n) if self.scoped_local_name(n).is_none() => {
                *self.range_limits.get(n)?
            }
            _ => return None,
        };
        let item = self.generator_item_maximum(element, index, limit)?;
        if limit.checked_mul(item)? > i64::MAX as u128 {
            return None;
        }
        let var = |name: &str| Expr {
            kind: ExprKind::Name(name.to_owned()),
            span,
        };
        let int = |n| Expr {
            kind: ExprKind::Int(n),
            span,
        };
        let binary = |op, left, right| Expr {
            kind: ExprKind::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            },
            span,
        };
        let upper = binary(BinaryOp::Mul, var(index), int(item));
        let lower = binary(BinaryOp::LessEq, int(0), var(result));
        let bounded = binary(BinaryOp::LessEq, var(result), upper);
        Some(ContractClause {
            kind: ContractKind::Invariant,
            condition: binary(BinaryOp::And, lower, bounded),
            span,
            end_line: span.line,
            olds: Vec::new(),
            text: format!("generator sum between 0 and {index} * {item}"),
        })
    }
}
