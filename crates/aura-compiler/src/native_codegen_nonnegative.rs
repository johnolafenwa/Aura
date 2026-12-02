//! Finds the integer locals of a function that never hold a negative value.
//!
//! `x % m` and `x // m` round toward negative infinity, so native code
//! divides with the machine's truncating division and then corrects a
//! remainder whose sign is not the divisor's. When `x` is never negative
//! the truncated remainder is not negative either, and the correction
//! is needed only for a negative divisor: for a constant one LLVM then
//! drops it. A checksum loop such as `a = (a + byte) % 65521` pays the
//! correction on every pass otherwise, since LLVM does not follow the sign
//! of `a` around the loop.
//!
//! A local qualifies when nothing but plain reads and assignments reaches
//! it (see `range_loops::escapes`), it is not a parameter, and every value
//! the function assigns it is not negative, given the locals found so far:
//!
//! - an integer literal (a negative one is a negation, which never
//!   qualifies);
//! - a copy of a qualifying local;
//! - a sum or a product of two values that are not negative: a result past
//!   the type's greatest value stops the program, or was proved not to
//!   occur, so it is the exact sum or product (an operation with no
//!   check at all does not qualify);
//! - a floor remainder by a value that is not negative, which lies in
//!   `0..m` (a divisor of zero stops the program);
//! - a floor quotient of two values that are not negative;
//! - a bitwise `&` with a value that is not negative, a `|` or `^` of two,
//!   and a right shift of one;
//! - a cast of a local of an unsigned integer type narrower than 64 bits;
//! - the length of a list.
//!
//! The search starts from every candidate and drops each local one of
//! whose values does not qualify, until nothing changes, so a loop that
//! feeds a local back into itself (`h = (h * 31 + c) % m`) keeps it. A
//! local is read only after it is assigned, or holds the zero native code
//! starts every local with.

use std::collections::{HashMap, HashSet};

use aura_core::types::Type;

use super::range_loops::{changes, escapes, terminator_changes};
use crate::ast::BinaryOp;
use crate::mir::{ArithmeticTrap, CallTarget, Instruction, MirFunction, Operand, Rvalue};
use crate::runtime_ops::{ListOp, RuntimeOp};

/// The locals of `function` that never hold a negative value.
pub(super) fn nonnegative_locals(function: &MirFunction) -> HashSet<String> {
    let types = function
        .local_types
        .iter()
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    let mut values: HashMap<&str, Vec<&Rvalue>> = HashMap::new();
    let mut other = HashSet::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::Assign { target, value } = instruction {
                values.entry(target.as_str()).or_default().push(value);
            }
        }
    }
    let mut found = values
        .keys()
        .copied()
        .filter(|local| {
            !local.contains(['.', '['])
                && is_int64(types.get(local).copied())
                && !function.params.iter().any(|param| param.name == *local)
        })
        .collect::<HashSet<_>>();
    // A local some other instruction or a terminator writes, or that a
    // loan, closure, or task reaches, may hold anything.
    for block in &function.blocks {
        for local in &found {
            let written = block.instructions.iter().any(|instruction| {
                !matches!(instruction, Instruction::Assign { target, .. } if target == local)
                    && changes(instruction, local)
            });
            if written || terminator_changes(&block.terminator, local) {
                other.insert(*local);
            }
        }
    }
    found.retain(|local| !other.contains(local) && !escapes(function, local));
    loop {
        let dropped = found
            .iter()
            .copied()
            .filter(|local| {
                !values[local]
                    .iter()
                    .all(|value| nonnegative(value, &found, &types))
            })
            .collect::<Vec<_>>();
        if dropped.is_empty() {
            break;
        }
        for local in dropped {
            found.remove(local);
        }
    }
    found.into_iter().map(str::to_string).collect()
}

fn is_int64(ty: Option<&Type>) -> bool {
    matches!(ty, Some(Type::Named(name, args)) if name == "int64" && args.is_empty())
}

/// Whether `operand` is never negative, given the locals `found`.
pub(super) fn nonnegative_operand(operand: &Operand, found: &HashSet<&str>) -> bool {
    match operand {
        Operand::Int(value) => i64::try_from(*value).is_ok(),
        Operand::Place(place) | Operand::MovePlace(place) => found.contains(place.as_str()),
        _ => false,
    }
}

fn nonnegative(value: &Rvalue, found: &HashSet<&str>, types: &HashMap<&str, &Type>) -> bool {
    let operand = |operand: &Operand| nonnegative_operand(operand, found);
    match value {
        Rvalue::Use(value) => operand(value),
        Rvalue::Binary {
            op,
            left,
            right,
            trap,
            ..
        } => match op {
            BinaryOp::Add | BinaryOp::Mul => {
                (trap.checks_overflow() || *trap == ArithmeticTrap::Proved)
                    && operand(left)
                    && operand(right)
            }
            BinaryOp::FloorDiv | BinaryOp::BitOr | BinaryOp::BitXor => {
                operand(left) && operand(right)
            }
            BinaryOp::Mod => operand(right),
            BinaryOp::BitAnd => operand(left) || operand(right),
            BinaryOp::Shr => operand(left),
            _ => false,
        },
        Rvalue::Cast {
            value: Operand::Place(place) | Operand::MovePlace(place),
            ..
        } => matches!(
            types.get(place.as_str()),
            Some(Type::Named(name, args))
                if args.is_empty() && matches!(name.as_str(), "uint8" | "uint16" | "uint32")
        ),
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::Len),
                    ..
                },
            ..
        } => true,
        _ => false,
    }
}

#[cfg(test)]
#[path = "native_codegen_nonnegative_tests.rs"]
mod tests;
