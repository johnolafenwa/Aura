# ADR-0316: A budget limits the time of a call inside its task

Status: Accepted.

## Context

A sandbox costs a process for each call. A program that only wants to give up
on slow work needs something lighter. `Task.result(timeout=...)` stops waiting
for a task and does not stop the task.

## Decision

- `control.budget(time, function, arguments...)` is `control.recover` with a
  deadline, and returns the same `Result[T, control.Trap]`. The trap for a
  deadline is `AU4012`.
- The deadline lives in the cancellation context of the task. Child tasks
  inherit it, and the earliest of nested deadlines counts.
- Waits end at the deadline. Loops and calls look at it where they already
  stop to let other tasks run, so code without a budget pays nothing new.
- The rest of the call unwinds as for any trap: `with` exits run and owned
  values are released.
- A recovery inside the call cannot keep the time. After the deadline the next
  check stops the call again. A call that returns after its deadline is an
  `Err` as well.
- There is no memory budget. All tasks share an allocator that does not record
  which task a block belongs to, and a block often moves between tasks.
  Recording it would slow every allocation.

## Alternatives

- **Cancel the task.** Cancellation is a request, and a loop that computes
  never sees it.
- **A new error type.** A deadline is one more reason for a call to end, and
  the code already tells traps apart.

## Consequences

One long operation inside the runtime, or a call to C, ends before the
deadline is noticed. A budget is not a security boundary.
