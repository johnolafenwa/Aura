//! The lane operators of the integer vectors in `simd` (ADR-0285).
//!
//! `a + b`, `a - b`, `a * b` and `-a` on `simd.I64x2` and `simd.I64x4`
//! compute each lane with the builtin `int64` operator, which traps when
//! that lane overflows. Their trait implementations cannot carry a
//! `requires`, so the library marks them `@trusted` and states nothing a
//! caller must prove. Without a model, a caller's `a + b` was "proved 0 of
//! 0" though it can trap. Here each lane is the exact integer result, and
//! the caller proves that every lane stays inside its type, as it does for
//! a scalar `+`.

use super::exec::{Exec, State, Val};
use crate::mir::MirArg;
use crate::sema::Type;

/// The SMT operator of a lane operator method of an integer vector, and
/// whether the method takes a right-hand operand.
fn lane_operator(function: &str) -> Option<(&'static str, bool)> {
    for vector in ["simd.I64x2", "simd.I64x4"] {
        let binary =
            |name: &str, method: &str| format!("{name}[{vector}, {vector}] for {vector}.{method}");
        if function == binary("Add", "add") {
            return Some(("+", true));
        }
        if function == binary("Sub", "sub") {
            return Some(("-", true));
        }
        if function == binary("Mul", "mul") {
            return Some(("*", true));
        }
        if function == format!("Neg[{vector}] for {vector}.neg") {
            return Some(("-", false));
        }
    }
    None
}

/// A vector's class name and its lanes: each field name, SMT term and type.
type Lanes = (String, Vec<(String, String, super::exec::IntTy)>);

/// The `int64` lanes of a vector value, in field order, when the encoding
/// knows them.
fn lanes(value: &Val) -> Option<Lanes> {
    let Val::Record(class, fields) = value else {
        return None;
    };
    let mut lanes = Vec::new();
    for (name, field) in fields {
        let Val::Int(term, ty) = field else {
            return None;
        };
        lanes.push((name.clone(), term.clone(), *ty));
    }
    Some((class.clone(), lanes))
}

impl<'a> Exec<'a> {
    /// The vector a lane operator of `simd.I64x2` or `simd.I64x4` gives,
    /// with a range check on each lane at the call. `None` when `function`
    /// is no such operator or the operands are not known vectors.
    pub(super) fn simd_lane_call(
        &mut self,
        state: &mut State,
        function: &str,
        object: &crate::mir::Operand,
        args: &[MirArg],
        _ty: Option<&Type>,
    ) -> Option<Val> {
        let (op, binary) = lane_operator(function)?;
        let left = self.operand(state, object, None);
        let (class, left) = lanes(&left)?;
        let right = if binary {
            let arg = args.first()?;
            let right = self.operand(state, &arg.value, None);
            let (right_class, right) = lanes(&right)?;
            if right_class != class || right.len() != left.len() {
                return None;
            }
            Some(right)
        } else {
            None
        };
        let pc = state.pc.clone();
        let span = self.span;
        let mut fields = Vec::new();
        for (index, (name, term, ty)) in left.iter().enumerate() {
            let expression = match &right {
                Some(right) => format!("({op} {term} {})", right[index].1),
                None => format!("(- {term})"),
            };
            let result = self.define("Int", "lane", expression);
            self.oblige_range_at(&pc, span, &result, *ty);
            fields.push((name.clone(), Val::Int(result, *ty)));
        }
        Some(Val::Record(class, fields))
    }
}

#[cfg(test)]
mod tests {
    use super::lane_operator;

    #[test]
    fn only_the_integer_vector_operators_are_lane_operators() {
        assert_eq!(
            lane_operator("Add[simd.I64x4, simd.I64x4] for simd.I64x4.add"),
            Some(("+", true))
        );
        assert_eq!(
            lane_operator("Neg[simd.I64x2] for simd.I64x2.neg"),
            Some(("-", false))
        );
        assert_eq!(
            lane_operator("Mul[simd.I64x2, simd.I64x2] for simd.I64x2.mul"),
            Some(("*", true))
        );
        assert_eq!(
            lane_operator("Add[simd.F64x4, simd.F64x4] for simd.F64x4.add"),
            None
        );
        assert_eq!(
            lane_operator("Add[app.I64x4, app.I64x4] for app.I64x4.add"),
            None
        );
        assert_eq!(lane_operator("simd.I64x4.sum"), None);
    }
}
