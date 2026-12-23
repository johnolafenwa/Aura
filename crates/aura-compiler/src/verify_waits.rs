//! `Duration` values, and the waits that take one: `sleep`, `select`, the
//! `timeout` of queue and task calls, and `control.retry` (ADR-0310).
//!
//! A `Duration` is its count of nanoseconds, which the runtime holds in an
//! `i128`. Making one never stops the program. Waiting for one does when it
//! is negative or longer than the host timer counts, so the check is at the
//! wait.

use super::exec::{and, conjoin, lit, Exec, Goal, State, Val};
use super::ObligationKind;
use crate::ast::BinaryOp;
use crate::diag::Span;
use crate::mir::{CallTarget, Instruction, MirArg, Operand, Rvalue};
use crate::runtime_ops::{FunctionOp, QueueOp, RuntimeOp, TaskOp};
use crate::sema::Type;

/// The longest wait the verifier accepts, in nanoseconds: 292 years. Every
/// host's timer counts further than this from any time a process can reach.
const LONGEST_WAIT: i64 = i64::MAX;

const RETRY_VALIDATE: &str = "control::__retry_validate";
const RETRY_NEXT_BACKOFF: &str = "control::__retry_next_backoff";

pub(super) fn is_duration(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "Duration" && args.is_empty())
}

/// The `Duration` of `nanoseconds`.
pub(super) fn literal(nanoseconds: i128) -> Val {
    Val::Duration(lit(nanoseconds))
}

/// The SMT term of `a op b` for two counts of nanoseconds, when `op`
/// compares.
pub(super) fn comparison(op: BinaryOp, a: &str, b: &str) -> Option<String> {
    Some(match op {
        BinaryOp::Less => format!("(< {a} {b})"),
        BinaryOp::LessEq => format!("(<= {a} {b})"),
        BinaryOp::Greater => format!("(> {a} {b})"),
        BinaryOp::GreaterEq => format!("(>= {a} {b})"),
        BinaryOp::Eq => format!("(= {a} {b})"),
        BinaryOp::NotEq => format!("(not (= {a} {b}))"),
        _ => return None,
    })
}

/// The nanoseconds of `lhs op rhs`, for the forms `Duration` has: `+` and
/// `-` of two, `*` by an integer on either side, and `//` by one. With `//`
/// it also gives the divisor.
fn arithmetic(op: BinaryOp, lhs: &Val, rhs: &Val) -> Option<(String, Option<String>)> {
    Some(match (op, lhs, rhs) {
        (BinaryOp::Add, Val::Duration(a), Val::Duration(b)) => (format!("(+ {a} {b})"), None),
        (BinaryOp::Sub, Val::Duration(a), Val::Duration(b)) => (format!("(- {a} {b})"), None),
        (BinaryOp::Mul, Val::Duration(a), Val::Int(b, _))
        | (BinaryOp::Mul, Val::Int(a, _), Val::Duration(b)) => (format!("(* {a} {b})"), None),
        (BinaryOp::FloorDiv, Val::Duration(a), Val::Int(b, _)) => {
            (super::spec::division_term(op, a, b), Some(b.clone()))
        }
        _ => return None,
    })
}

/// Whether the runtime can hold `nanoseconds`.
fn in_range(nanoseconds: &str) -> String {
    format!(
        "(and (<= {} {nanoseconds}) (<= {nanoseconds} {}))",
        lit(i128::MIN),
        i128::MAX
    )
}

/// `lhs op rhs` of a contract, when it makes a `Duration`. What it needs to
/// have a value goes to `wd`.
pub(super) fn spec_arithmetic(
    op: BinaryOp,
    lhs: &Val,
    rhs: &Val,
    wd: &mut Vec<String>,
) -> Option<Val> {
    let (term, divisor) = arithmetic(op, lhs, rhs)?;
    wd.extend(divisor.map(|divisor| format!("(not (= {divisor} 0))")));
    wd.push(in_range(&term));
    Some(Val::Duration(term))
}

impl Exec<'_> {
    /// `lhs op rhs` when it makes a `Duration`, with the checks the runtime
    /// makes: the divisor is not zero, and the result fits. They stay in the
    /// program also when they are proved, since the runtime function that
    /// computes the result makes them.
    pub(super) fn duration_arithmetic(
        &mut self,
        pc: &str,
        span: Span,
        op: BinaryOp,
        (lhs, rhs): (&Val, &Val),
    ) -> Option<Val> {
        let (term, divisor) = arithmetic(op, lhs, rhs)?;
        let trap_site = self.set_trap_site(false);
        let (term, pc) = match divisor {
            Some(divisor) => {
                let nonzero = format!("(not (= {divisor} 0))");
                self.oblige(
                    ObligationKind::DivisionByZero,
                    span,
                    "divisor is not zero",
                    pc,
                    Goal::Holds(nonzero.clone()),
                );
                // A zero divisor stops the program before the value exists.
                (format!("(ite (= {divisor} 0) 0 {term})"), and(pc, &nonzero))
            }
            None => (term, pc.to_string()),
        };
        let result = self.define("Int", "duration", term);
        self.oblige(
            ObligationKind::Overflow,
            span,
            "duration result in range",
            &pc,
            Goal::Holds(in_range(&result)),
        );
        self.set_trap_site(trap_site);
        Some(Val::Duration(result))
    }

    /// Any `Duration`: an `i128` count of nanoseconds.
    pub(super) fn fresh_duration(&mut self, hint: &str) -> Val {
        let name = self.fresh_const("Int", hint);
        self.fact(in_range(&name));
        Val::Duration(name)
    }

    /// `Duration.ms(amount)` and its siblings. An `int64` count of at most
    /// minutes always fits the `i128`, so nothing here can stop the program.
    pub(super) fn made_duration(&mut self, function: FunctionOp, amount: &Val) -> Option<Val> {
        let unit = match function {
            FunctionOp::DurationMilliseconds => crate::runtime_value::NANOS_PER_MILLISECOND,
            FunctionOp::DurationSeconds => crate::runtime_value::NANOS_PER_SECOND,
            FunctionOp::DurationMinutes => crate::runtime_value::NANOS_PER_MINUTE,
            _ => return None,
        };
        let Val::Int(amount, _) = amount else {
            return None;
        };
        let nanoseconds = self.define("Int", "duration", format!("(* {amount} {unit})"));
        Some(Val::Duration(nanoseconds))
    }

    /// Proves that each `Duration` the call waits for is one the host timer
    /// can hold. The runtime checks it too, so an open check stays its
    /// run-time check.
    pub(super) fn oblige_waits(&mut self, state: &mut State, callee: &CallTarget, args: &[MirArg]) {
        let CallTarget::Runtime { op, .. } = callee else {
            return;
        };
        let last = args.len().saturating_sub(1);
        let waits: Vec<usize> = match op {
            RuntimeOp::Function(FunctionOp::Sleep) if !self.waits_for_backoff(args) => vec![0],
            RuntimeOp::Function(FunctionOp::Select) => (0..args.len())
                .filter(|&index| {
                    self.operand_type(&args[index].value)
                        .is_some_and(|ty| is_duration(&ty))
                })
                .collect(),
            RuntimeOp::Function(FunctionOp::WaitAnyTimeout | FunctionOp::WaitAllTimeout)
            | RuntimeOp::Queue(
                QueueOp::PutTimeout
                | QueueOp::GetTimeout
                | QueueOp::PollTimeout
                | QueueOp::GetOrTimeout,
            )
            | RuntimeOp::Task(
                TaskOp::ResultTimeout | TaskOp::PollTimeout | TaskOp::ResultOrTimeout,
            ) => vec![last],
            RuntimeOp::Host(host) if host.name() == RETRY_VALIDATE => {
                return self.oblige_retry(state, args);
            }
            _ => return,
        };
        let what = format!(
            "the wait of `{}` is not negative and at most 292 years",
            op.name()
        );
        for index in waits {
            self.oblige_wait(state, &args[index].value, &what);
        }
    }

    fn oblige_wait(&mut self, state: &mut State, wait: &Operand, what: &str) {
        let goal = match self.operand(state, wait, None) {
            Val::Duration(wait) => Goal::Holds(conjoin(&[
                format!("(<= 0 {wait})"),
                format!("(<= {wait} {LONGEST_WAIT})"),
            ])),
            _ => Goal::Unsupported("this duration is not modeled yet".into()),
        };
        let pc = state.pc.clone();
        self.oblige_library(self.span, what, &pc, goal);
    }

    /// The arguments `control.retry` checks before its first attempt.
    fn oblige_retry(&mut self, state: &mut State, args: &[MirArg]) {
        let [attempts, backoff] = args else {
            return;
        };
        let goal = match self.operand(state, &attempts.value, None) {
            Val::Int(attempts, _) => Goal::Holds(format!("(<= 1 {attempts})")),
            _ => Goal::Unsupported("this `max_attempts` is not modeled yet".into()),
        };
        let pc = state.pc.clone();
        self.oblige_library(
            self.span,
            "`max_attempts` of `control.retry` is at least 1",
            &pc,
            goal,
        );
        self.oblige_wait(
            state,
            &backoff.value,
            "`initial_backoff` of `control.retry` is not negative and at most 292 years",
        );
    }

    /// Whether a `sleep` waits for the backoff of the retry loop
    /// `control.retry` expands to. That backoff starts as the checked
    /// `initial_backoff`, and it doubles only after the program has slept
    /// for it, so it leaves the timer's range only after 146 years asleep.
    fn waits_for_backoff(&self, args: &[MirArg]) -> bool {
        let Some(Operand::Place(place)) = args.first().map(|arg| &arg.value) else {
            return false;
        };
        self.function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| {
                matches!(
                    instruction,
                    Instruction::Assign {
                        target,
                        value: Rvalue::Call {
                            callee: CallTarget::Runtime {
                                op: RuntimeOp::Host(host),
                                ..
                            },
                            ..
                        },
                    } if target == place && host.name() == RETRY_NEXT_BACKOFF
                )
            })
    }
}
