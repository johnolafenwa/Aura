//! Combine two integer Duration constructors before boxing the result.
//! The largest unit is 60 billion nanoseconds. Even the sum of two
//! products at the signed 64-bit limits fits in a signed 128-bit value.
//! Keep both counts in evaluation order, including any call or trap
//! that computes the second one.

use std::cell::OnceCell;

use super::range_loops::assigned;
use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

struct Part<'a> {
    name: &'a str,
    count: &'a str,
    scale: i64,
}

fn constructor(inst: &Instruction) -> Option<Part<'_>> {
    let (
        name,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::Function(op),
                    receiver: None,
                    receiver_place: None,
                },
            args,
            ..
        },
    ) = assigned(inst)?
    else {
        return None;
    };
    let scale = match op {
        FunctionOp::DurationMilliseconds => crate::runtime_value::NANOS_PER_MILLISECOND,
        FunctionOp::DurationSeconds => crate::runtime_value::NANOS_PER_SECOND,
        FunctionOp::DurationMinutes => crate::runtime_value::NANOS_PER_MINUTE,
        _ => return None,
    };
    let [MirArg {
        value: Operand::Place(count),
        writeback_place: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    (name.starts_with("%t") && !name.contains(['.', '[']) && !count.contains(['.', '['])).then_some(
        Part {
            name,
            count,
            scale: scale as i64,
        },
    )
}

/// Count writes, reads, cleanups and loan edges once per function, and
/// only when we have a candidate pair. Each temporary must occur exactly
/// twice, at its constructor and at the binary expression.
pub(super) struct References<'a> {
    function: &'a MirFunction,
    counts: OnceCell<HashMap<&'a str, usize>>,
}

impl<'a> References<'a> {
    pub(super) fn new(function: &'a MirFunction) -> Self {
        Self {
            function,
            counts: OnceCell::new(),
        }
    }

    fn private(&self, name: &str) -> bool {
        self.count(name) == 2
    }

    pub(super) fn count(&self, name: &str) -> usize {
        let counts = self.counts.get_or_init(|| {
            let mut counts = HashMap::new();
            let mut places = Vec::new();
            for block in &self.function.blocks {
                for inst in &block.instructions {
                    if let Some((target, _)) = assigned(inst) {
                        places.push(target);
                    }
                    instruction_place_mentions(inst, &mut places);
                }
                places.extend(terminator_place_mentions(&block.terminator));
                for place in places.drain(..) {
                    *counts.entry(list_snapshots::root(place)).or_default() += 1;
                }
            }
            counts
        });
        counts.get(name).copied().unwrap_or(0)
    }
}

impl FunctionCompiler<'_> {
    pub(super) fn combine_durations(
        &mut self,
        references: &References<'_>,
        block: &BasicBlock,
        pos: usize,
    ) -> Result<Option<usize>, String> {
        let rest = &block.instructions[pos..];
        let Some(left) = constructor(&rest[0]) else {
            return Ok(None);
        };
        if self.deferred_element_retain.is_some() {
            return Ok(None);
        }
        let int = DirectType::Scalar(ScalarKind::Int64);
        // Only accept a short run of scalar assignments between the
        // constructors. They still execute in their original order.
        let mut i = 1;
        while let Some((
            dst,
            Rvalue::Use(_)
            | Rvalue::Unary { .. }
            | Rvalue::Binary { .. }
            | Rvalue::Call {
                callee: CallTarget::Name(_) | CallTarget::Member { .. },
                ..
            },
        )) = rest.get(i).and_then(assigned)
        {
            if i > 8 || !dst.starts_with("%t") || self.variable_types.get(dst) != Some(&int) {
                return Ok(None);
            }
            i += 1;
        }
        let Some(mut right) = rest.get(i).and_then(constructor) else {
            return Ok(None);
        };
        let Some((
            target,
            Rvalue::Binary {
                op: op @ (BinaryOp::Add | BinaryOp::Sub),
                left: Operand::Place(a),
                right: Operand::Place(b),
                ..
            },
        )) = rest.get(i + 1).and_then(assigned)
        else {
            return Ok(None);
        };
        let duration = DirectType::Opaque(Type::named("Duration"));
        if a != left.name
            || b != right.name
            || a == b
            || target == a
            || target == b
            || !target.starts_with("%t")
            || [a.as_str(), b.as_str(), target]
                .iter()
                .any(|name| self.variable_types.get(*name) != Some(&duration))
            || [left.count, right.count]
                .iter()
                .any(|name| self.variable_types.get(*name) != Some(&int))
            || !references.private(a)
            || !references.private(b)
        {
            return Ok(None);
        }
        if *op == BinaryOp::Sub {
            // Negate the small unit rather than the possibly minimum count.
            right.scale = -right.scale;
        }
        let x = self.load_root(left.count)?.values[0];
        for (offset, inst) in rest.iter().enumerate().take(i).skip(1) {
            self.current_snapshot_instruction = pos + offset;
            self.compile_instruction(&block.label, pos + offset, inst)?;
        }
        self.current_snapshot_instruction = pos + i + 1;
        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let y = self.load_root(right.count)?.values[0];
        let (lo1, hi1) = self.duration_words(x, left.scale);
        let (lo2, hi2) = self.duration_words(y, right.scale);
        let (low, carry) = self.builder.uadd_overflow(lo1, lo2);
        let carry = self.builder.uextend(types::I64, carry);
        let top = self.builder.iadd(hi1, hi2);
        let high = self.builder.iadd(top, carry);
        let words =
            self.runtime_call_results(self.runtime[RuntimeFn::DurationLiteral], &[low, high]);
        let value = self.owned_opaque_result(words, Type::named("Duration"));
        self.store_place(target, value)?;
        self.release_all_temporary_owned();
        Ok(Some(i + 1))
    }

    fn duration_words(&mut self, count: Val, scale: i64) -> (Val, Val) {
        let unit = self.builder.iconst(types::I64, scale);
        (
            self.builder.imul(count, unit),
            self.builder.smul_high(count, unit),
        )
    }
}
