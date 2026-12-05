# ADR-0239: An unproved library precondition is a runtime check

Status: Accepted.

## Context

ADR-0221 fails a function whose written check is not proved, including a
`requires` at a call. Once library functions carry `requires`, every
program that calls `BigInt.pow` with an exponent it cannot bound would fail,
although the library checks the clause on entry, as a list checks an index.
The bounds and shape rules of `Array` and `tensor` members are the same kind
of check.

## Decision

A `requires` of a standard library function at a call from outside its
module, and an `Array` or `tensor` bounds or shape rule, is a library
obligation. When it is not proved, the calling function is runtime-checked,
not failed. A call the solver shows breaks it still reports the
counterexample. A `requires` the caller's own code wrote stays a written
check. `Obligation::is_written()` and the report field `library` mark the
difference, and the build verification of phase 2 uses the same rule. The
strict level (ADR-0220 plan, phase 8) will count library obligations as
written.

## Consequences

Adding a `requires` to a library function never breaks a caller's build.
The status of a caller may move from proved to runtime-checked when a
library function gains a precondition it does not prove.
