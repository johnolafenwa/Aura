# Task Preemption

Use elapsed monotonic time at existing automatic yield points on both backends.
Budget 5 ms per dispatch. Preserve earlier voluntary and local fairness yields.
An expired task goes behind ready work even when only remote queues have work.
No timer interrupts Rust, generated frames or a lock operation. Keep the
single-task native elision. Measure release binaries on identical inputs with
Callgrind and alternating wall-time runs.

## Ownership

Steal the right to dispatch a preempted task. Keep the physical stack on
its carrier thread. A scheduler worker owns a logical run queue and may
dispatch through another carrier. Never send a live corosensei stack,
Rust thread-local reference or native frame map across threads. A task
has one active dispatch and keeps its holder identity across scheduling.
Test remote dispatch and progress separately from elapsed time.

## Blocking Operations

Use the existing reactor for timers and sockets and the blocking service
for synchronous work. Run explicitly marked blocking foreign calls through
a scheduler-aware boundary. Wait for completion before releasing buffers,
even on cancellation. Propagate submission and host errors to the caller.
Keep ordinary foreign calls synchronous for thread-affine libraries.

## Limits

No hard latency bound applies to a long basic block, host operation or
saturated service. Cancellation remains explicit. Exclude asynchronous
stack unwinding and signal handlers because they cannot preserve portable
cleanup and thread-local invariants.
