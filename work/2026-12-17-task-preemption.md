# Task Preemption

## Goal

Give CPU-bound tasks a fair turn across worker queues. Let other tasks
run while a task waits for host I/O or a blocking foreign function.

## Design

[Checkpoint 88](../architecture_docs/88-preemption-design-checkpoint.md)
covers the scheduler and blocking boundaries. Both backends use the
compiler's loop and call checks. An elapsed 5 ms slice makes a task
eligible for scheduling by another worker. Its stack stays on its
original thread to preserve thread-local state. Tasks sharing one
thread still execute one at a time.

When another task can run, process launch and pipe setup use a pool
thread. The caller waits through an accepted launch to keep ownership
of the returned process.

The foreign declaration suffix `blocking` lets the caller wait while
other tasks run on its worker. Synchronous declarations keep their
thread affinity. Preemption preserves lock ownership and leaves
cancellation to explicit checks and scheduler-aware waits.

## Integration

The root npm audit gate required a lockfile update from Vite 7.3.7
to 7.3.8. This patch changes the documentation build dependency only.

## Verification

The manual and book describe scheduling, cancellation, worker limits
and lock ownership. The site build, 11 documentation site tests, 12
identity tests, generated documentation check and diff check passed.
The combined local run passed 3,206 compiler library tests, 1,928 runtime
unit tests and 1,268 documentation examples. Clippy, formatting, audit and
the native binary size checks passed. The compiler library coverage run
also passed. The item PRs passed hosted Linux, macOS and Windows checks.

Runtime tests use forced slice expiry and counters. The one-worker
starvation example expects 16 arrivals over four rounds. Checkpoint 88 compares
Callgrind instruction counts and wall time on identical inputs against
`f931c6fd7db444ad5b09c62fc466c4499b2ffe69`.

## Follow-Up

Stealing changes dispatch ownership and child routing. Two suspended
stacks on one carrier cannot run in parallel. Moving those frames would
require a representation that preserves thread-local references.

The CLI registration timeout test missed its first print on loaded Linux
runners. Keep its assertion and track the 100 ms startup budget separately.
