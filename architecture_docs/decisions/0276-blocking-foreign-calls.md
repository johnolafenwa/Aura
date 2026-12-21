# 0276. Blocking Foreign Calls

Accepted.

An extern declaration can end in `blocking`, after its optional C symbol
and before its contract. The caller waits synchronously. On hosted targets
the blocking I/O pool makes the C call, freeing the worker for other tasks.
Keep ordinary declarations on their caller for thread-affine libraries.
Freestanding code has no scheduler and calls C directly.

A blocking declaration promises that the library accepts calls from pool
threads and never calls Aura back. Reject callback parameters and implicit
handle destructors with AU4100. Destructors can run after scheduler shutdown.
The caller remains responsible for the validity of pointers, including
returned addresses, across the handoff.

The MIR interpreter lends its marshalled arguments to the worker. Native
code generates a C entry point that reads the argument words and saves the
results in the caller's frame. Both paths wait without a cancellation token.
Task teardown must revoke a queued borrow or wait for a running borrow before
unwinding or resetting any stack. This can delay shutdown indefinitely if
the library never returns. Saturating the pool can delay unrelated file I/O.
