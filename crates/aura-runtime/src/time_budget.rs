//! `control.budget` (ADR-0316): a deadline on one call in the running task.
//!
//! The deadline travels with the task's cancellation context, so every wait
//! and every task the call starts sees it. A wait that passes it ends as a
//! cancelled one does, and a loop or a recursive call that passes it traps at
//! its next checkpoint. Either way the call ends with the trap `AU4012`,
//! which `control.budget` hands back as a value.

use std::time::Duration;

use super::*;

/// The time one call may take.
#[derive(Clone, Copy, Debug)]
pub(super) struct TimeBudget {
    deadline: Instant,
    limit: i128,
}

impl TimeBudget {
    pub(super) fn new(nanoseconds: i128) -> Self {
        let now = Instant::now();
        let length = Duration::from_nanos(u64::try_from(nanoseconds.max(0)).unwrap_or(u64::MAX));
        // A deadline the clock cannot hold is centuries away.
        let deadline = now
            .checked_add(length)
            .unwrap_or(now + Duration::from_secs(1 << 32));
        Self {
            deadline,
            limit: nanoseconds,
        }
    }

    pub(super) fn deadline(self) -> Instant {
        self.deadline
    }

    pub(super) fn expired(self) -> bool {
        Instant::now() >= self.deadline
    }

    /// The budget that ends first.
    pub(super) fn earlier(first: Option<Self>, second: Option<Self>) -> Option<Self> {
        match (first, second) {
            (Some(first), Some(second)) if second.deadline < first.deadline => Some(second),
            (first, second) => first.or(second),
        }
    }

    fn trap(self) -> Diagnostic {
        Diagnostic::coded(
            "AU4012",
            format!(
                "the call used more time than its budget of {}",
                Value::Duration(self.limit).render()
            ),
        )
    }
}

/// The budgets of one task's active `control.budget` calls.
#[derive(Default)]
pub(super) struct TaskBudgets {
    /// What each active call put its own budget in place of, and whether
    /// `unwinding` was set then.
    outer: RefCell<Vec<(Option<TimeBudget>, bool)>>,
    /// Set from the trap a checkpoint raised, or the wait that ended, until
    /// something catches it, so that the `with` exits in between run to
    /// their end.
    unwinding: Cell<bool>,
}

fn current_budget() -> Option<TimeBudget> {
    CURRENT_LIGHTWEIGHT_TASK_CANCELLATION
        .with(|slot| slot.borrow().as_ref().and_then(|context| context.budget))
}

fn set_budget(budget: Option<TimeBudget>) {
    let cancellation = CURRENT_LIGHTWEIGHT_TASK_CANCELLATION.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.get_or_insert_default().budget = budget;
        slot.clone()
    });
    with_current_lightweight_task_context(|context| {
        *context.cancellation.borrow_mut() = cancellation;
    });
}

/// Starts a budget for the call the task makes next. A `with` exit that runs
/// because an outer budget is spent gets the whole of its own.
pub fn begin_time_budget(nanoseconds: i128) {
    let outer = current_budget();
    let unwinding = with_current_lightweight_task_context(|context| {
        let unwinding = context.budgets.unwinding.replace(false);
        context.budgets.outer.borrow_mut().push((outer, unwinding));
        unwinding
    })
    .unwrap_or(false);
    let own = Some(TimeBudget::new(nanoseconds));
    set_budget(if unwinding {
        own
    } else {
        TimeBudget::earlier(outer, own)
    });
}

/// Ends the innermost budget: its call returned, or its trap was caught.
pub fn end_time_budget() {
    let outer = with_current_lightweight_task_context(|context| {
        let (outer, unwinding) = context.budgets.outer.borrow_mut().pop().unwrap_or_default();
        context.budgets.unwinding.set(unwinding);
        outer
    });
    set_budget(outer.flatten());
}

/// Says that a cancelled task, or a call whose wait its budget ended, runs
/// its `with` exits next.
pub fn time_budget_unwinds() {
    with_current_lightweight_task_context(|context| context.budgets.unwinding.set(true));
}

/// Whether the task runs `with` exits now, for `time_budget_trap_caught`.
pub fn time_budget_unwinding() -> bool {
    with_current_lightweight_task_context(|context| context.budgets.unwinding.get())
        .unwrap_or(false)
}

/// The trap to raise at a checkpoint once the task's budget has run out.
pub fn time_budget_trap() -> Option<Diagnostic> {
    let budget = current_budget().filter(|budget| budget.expired())?;
    with_current_lightweight_task_context(|context| {
        (!context.budgets.unwinding.replace(true)).then(|| budget.trap())
    })
    .flatten()
}

/// Says that `control.recover` caught a trap. The function that goes on is
/// still inside its budget, and `before` says whether it runs a `with` exit.
pub fn time_budget_trap_caught(before: bool) {
    with_current_lightweight_task_context(|context| context.budgets.unwinding.set(before));
}

/// The trap that stands for a cancellation when only the budget is spent.
pub fn time_budget_cancellation() -> Option<Diagnostic> {
    CURRENT_LIGHTWEIGHT_TASK_CANCELLATION.with(|slot| {
        let slot = slot.borrow();
        let context = slot.as_ref()?;
        let budget = context.budget.filter(|budget| budget.expired())?;
        (!context.flagged()).then(|| budget.trap())
    })
}

#[cfg(test)]
#[path = "time_budget_tests.rs"]
mod tests;
