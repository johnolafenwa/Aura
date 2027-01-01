# ADR-0350: A proved check loses its condition

Status: Accepted.

## Context

ADR-0306 removes a proved check from a release build. What went was the
branch to the failure. The condition before it still ran, and so did the
copy an `old(...)` takes and the measure of a `decreases`. LLVM can drop a
comparison nobody reads, but not a loop over a list, a list copy or a
recursive call. A `forall` in a class invariant made each method call take
time in the length of the list. A ledger with proved contracts took 2.4
seconds for 50,000 payments, and 14 milliseconds without the conditions.

## Decision

**Lowering marks the code of each check.** For the verifier, and for a build
that removes checks, lowering puts `ProofStep::Begin` and `ProofStep::End`
around each stretch of code that only a check needs. A stretch is a
condition, an `old(...)` copy, a measure, or a class invariant check. Both
lowerings number the stretches alike. No other build has the marks.

**The verifier decides whether the stretch may go.** The place of its first
mark becomes a proved site when both of these hold:

- The code only reads. `Region::own_locals` lists the instructions and
  runtime operations it accepts, and refuses any it does not know. A call
  must be of a `spec def` or a class invariant.
- Every check inside the stretch is proved, on every path.

The second rule keeps proofs sound. Past an operation that may stop the
program, the verifier assumes that it did not. In `assert xs[i] == xs[i]`
the first read stops a run with a bad `i`, so a later `xs[i]` counts as in
range. If the assert went, the later read would have no check at all.

**Removal cuts the stretch out when nothing else reads its values.** For a
condition, the check it ends in must be gone first. Values that only cut
code read are cut next, until nothing changes. The blocks on both sides of a
cut are joined, so the passes that match code see the shape a program
without the check would have.

**Equal questions are asked once.** A check inside a stretch now stands for
two sites. The solver answers it once for both.

## Consequences

- A proved check costs nothing at run time. Its cost is build time.
- A condition can no longer stop the program. A proved `spec def` may
  recurse deeper than the stack allows, or overflow in its own arithmetic.
  A checked run stops there, and a build without the check goes on. The
  proof does not rely on such a stop: it assumes only that the condition
  holds.
- Whoever adds an instruction or runtime operation that only reads should
  add it to `own_locals`. Until then its checks keep their conditions.

## Alternatives

- **Leave dead code to LLVM.** It cannot prove that a runtime call has no
  effect, that a loop ends, or that a recursive function returns.
- **Lower proved checks to nothing.** The proof is about lowered code, so
  lowering would run twice, and the second result would not be the code the
  verifier read.
