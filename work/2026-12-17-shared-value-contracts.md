# Shared Value Contracts

## Goal

Prove a class invariant across mutex and queue boundaries while preserving
the existing contract checks on named tasks.

## Changes

The compiler inserts the hidden class invariant call before a mutex
receives an initial or replacement value, at lock release, before a queue
send and on a queue fallback. Generic code dispatches the check on the
actual class. The verifier assumes the top-level invariant when taking a
cell or receiving an item. Other facts about the prior value do not
survive the boundary.

The lock test exposed a projected write through a view. A write such as
`c.value = -1` used the whole projected path to find the loan and could
leave the old value at the underlying place. The verifier follows the
loan root through the existing place writer. The regression checks an
invalid release, an intermediate negative value repaired before release,
and a false assertion after the repair.

A named task already checks its preconditions at start and makes its
postconditions available on successful observation. The example uses
that result to restore a mutex invariant and send a valid item.

## Verification

All five initial focused tests failed on the base. The runtime fixture
uses trusted writers to exercise intentionally invalid publications.
The verifier tests use separate untrusted negative cases. The runtime
fixture also sends a scalar through the same generic function.

## Limits

The shared predicate belongs to the payload class. This rule does not
infer an invariant on each member of an arbitrary aggregate. A queue
receive does not identify its producer. The model does not infer progress
or execution order. An erased publisher relies on runtime dispatch.
