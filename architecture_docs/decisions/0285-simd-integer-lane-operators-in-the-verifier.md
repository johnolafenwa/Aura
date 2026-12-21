# 0285. SIMD Integer Lane Operators in the Verifier

## Context

`a + b`, `a - b`, `a * b` and `-a` on `simd.I64x2` and `simd.I64x4`
compute each lane with the builtin `int64` operator, which traps when a
lane overflows. The library's trait implementations cannot carry a
`requires`, so they are `@trusted` and state nothing a caller has to
prove. A caller's `a + b` was reported "proved 0 of 0" even though it
can trap at run time. The trap inside the library always stays, so
nothing was unsound, but strict verification hid a reachable trap.

## Decision

The verifier models these four operators the same way it models a scalar
`+`. Each result lane is the exact integer result of its operand lanes.
At the call, the caller has an overflow check that every lane stays
inside `int64`. Lane bounds the caller can prove discharge the check.
Otherwise it stays a run-time check, like any open overflow check. The
model applies only to the `simd` module's own vector types and only when
both operands are known vectors. In every other case the call keeps
falling back to the implementation's (empty) contract.

## Consequences

`aura verify` reports an unbounded vector add as runtime-checked instead
of proved. A caller can prove it by bounding the lanes in a `requires`.
Code that reads lanes of the result gets their exact values. Float
vectors need no model because their lanes never trap.
