# ADR-0242: `opaque spec def`, `reveal`, and recursive specs with a measure

Status: Accepted.

## Context

`spec_call` inlined a `spec def` body at every use and unfolded symbolic
recursion up to eight levels (`MAX_SPEC_DEPTH`). Large definitions slowed
every query that named them, and an inductive definition such as
`sum_to(n) = n + sum_to(n - 1)` stopped being modeled past the limit,
leaving the checks that used it not modeled.

## Decision

`opaque spec def` marks a module-level spec whose body the verifier hides.
A call becomes an application of an uninterpreted function
`spec!name!n` over the flattened arguments, with only the call's
`requires` obliged. `reveal name`, a proof-only statement, emits
`ProofStep::Reveal`; the executor records the reveal under the current path
condition, and every later call adds the equation `(=> pc (= app body))`.
`reveal` of a name that is not an opaque spec is `AU2048`.

A `spec def` may state `decreases`. A directly recursive module-level spec
with a measure over flattenable parameters is unfolded by name: each call
adds `(=> guard (=> defined (= app body)))` and the recursive calls inside
the body stay applications, so there is no depth limit. Before any such
equation is used, the executor proves the measure once per function, as an
erased `Decreases` obligation: from fresh parameters and the spec's
`requires`, the measure is at least 0 and gets smaller at every recursive
call in the body. Until that obligation is proved the equations would be
unsound (a spec `f(n) = f(n) + 1` proves `false`), so an unproved measure
keeps the function from being proved and keeps erased checks in release
builds.

## Consequences

Induction over recursive specs works like induction over lemmas. Mutual
recursion and spec methods keep the eight-level limit. An opaque spec
costs one uninterpreted symbol until revealed. The spec-quality lint for
an `ensures` that holds with the body erased now finds a function's own
`ensures` check by position, since the measure obligation shifts
positions.
