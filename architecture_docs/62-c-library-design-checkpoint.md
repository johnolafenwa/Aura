# C Libraries: Design Checkpoint

Status: **Accepted 2026-12-02 as ADR-0205.**

Aura code could not be called from an existing C or Python program unless
it was freestanding, and so had no runtime. This checkpoint records how a
hosted program becomes a library and what was weighed.

## Where A Call Runs

Three places were considered for the code of an exported function.

1. **On the calling C thread, directly.** The cheapest: a call costs what
   a callback costs, well under a microsecond. But hosted code expects a
   task. `start` refuses to run without a scheduler, and a wait would block
   the C thread with no worker to run the tasks it waits for. Only some
   functions would work, and nothing tells the author which.
2. **On the calling thread, as a one-task scheduler made per call.** Every
   feature would work, but each call would create a coordinator and a
   reactor and spawn worker threads: hundreds of microseconds.
3. **As a task on workers that outlive the call.** Every feature works.
   The cost is one handoff to a worker and one back.

Option 3 was taken. Measured on a 4-core cloud machine with a debug
runtime, a call to a function that does almost nothing cost 90
microseconds with round-robin placement, because the chosen worker was
usually asleep. Placing the call on the worker that ended the last call,
while it still spins, and spinning on the caller side for 50 microseconds,
brought it to about 10, and a release build takes about 3.

## Failure

A trap in Rust terms is a task failure, which the scheduler records on
the task. The caller waits for the task and reads its result. The
diagnostic is rendered with the program's source and kept per thread,
as `errno` is, behind `<name>_last_error()`. The result C sees is zero.

## Symbols

A shared library must not export the runtime's few thousand symbols:
two Aura libraries in one process would bind to each other's runtime.
Only the entries and the four library functions are exported, and on
Linux `-Bsymbolic` binds the runtime to itself. A static library cannot
hide them, so one program links at most one static Aura library.

## Not Decided Here

- Passing lists, arrays, classes or callbacks across the boundary.
- Generating Python or C++ bindings from the header.
- `--target` and `--debug` for libraries.
- A faster path for calls that never touch the scheduler.
