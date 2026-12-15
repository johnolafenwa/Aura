//! The members of `random.Rng` (ADR-0202).
//!
//! `Rng` is a compiler builtin, not a host function with a signature, so
//! its contract lives here rather than in `std/contracts/random.au`:
//!
//! - `next_int(lo, hi)` needs `lo < hi`, a library precondition the
//!   runtime checks (ADR-0239), and gives a value with
//!   `lo <= result < hi`.
//! - `next_float()` gives a value with `0.0 <= result < 1.0`.
//! - `shuffle(values)` keeps the length of `values`; the order it leaves
//!   is not modeled.

use super::exec::{scalar_term, Exec, FloatTy, Goal, IntTy, State, Val};
use crate::mir::MirArg;
use crate::runtime_ops::RngOp;

impl Exec<'_> {
    /// The result of the `Rng` member `op` called with `args`, or `None`
    /// when an operand is not modeled. `shuffle` writes its list back
    /// itself, keeping its length.
    pub(super) fn rng_member(
        &mut self,
        state: &mut State,
        op: RngOp,
        args: &[MirArg],
    ) -> Option<Val> {
        let pc = state.pc.clone();
        match op {
            RngOp::NextInt => {
                let mut bound = |index: usize| {
                    let arg = args.get(index)?;
                    let value = self.operand(state, &arg.value, Some(IntTy::INT64));
                    scalar_term(&value).map(str::to_string)
                };
                let (lo, hi) = (bound(0)?, bound(1)?);
                let span = self.span;
                self.oblige_library(
                    span,
                    "`Rng.next_int` needs `lo < hi`",
                    &pc,
                    Goal::Holds(format!("(< {lo} {hi})")),
                );
                let drawn = self.fresh_const("Int", "next_int");
                self.fact(format!("(and (<= {lo} {drawn}) (< {drawn} {hi}))"));
                Some(Val::Int(drawn, IntTy::INT64))
            }
            RngOp::NextFloat => {
                let float = FloatTy::F64;
                let drawn = self.fresh_const(float.sort(), "next_float");
                self.fact(format!(
                    "(and (fp.leq {} {drawn}) (fp.lt {drawn} {}))",
                    FloatTy::literal(0.0),
                    FloatTy::literal(1.0)
                ));
                Some(Val::Float(drawn, float))
            }
            RngOp::Shuffle => {
                let arg = args.first()?;
                let place = arg.writeback_place.clone()?;
                let Val::List { len, elem, .. } = self.operand(state, &arg.value, None) else {
                    return None;
                };
                let data = self.unmodeled("the order `Rng.shuffle` leaves", |exec| {
                    exec.fresh_store(&elem, "shuffled")
                });
                self.write_place(state, &place, Val::List { len, data, elem });
                Some(Val::Unit)
            }
        }
    }
}
