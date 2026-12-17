# Verifier Coverage

Base revision: `f931c6fd7db444ad5b09c62fc466c4499b2ffe69`.

## Shared State

Use the lock boundary to establish and check protected predicates. A writer must
restore the predicate before release. Keep the runtime guard when proof fails
to decide it. Check the arguments at spawn and expose the result contract only
on successful completion. Queue facts must hold for every producer. Forget
unprotected reads across tasks. Scheduling, progress and arbitrary interleavings
are outside the model because another task can run between accesses.

## Float Ranges

Compare rounded interval bounds with the existing exact IEEE solver on the same
goals. Keep separate facts for NaN, infinities and signed zero. A bound must
include every possible rounded result at the operation's width. A division
that traps gives no result on that path. Check integer conversion bounds before
using the result. Leave undecided comparisons runtime-checked.

## Tensor Metadata

Track device and element type alongside shape. Check compatibility at operations
that require it and propagate only metadata the implementation preserves.
Report known mismatches. Leave dynamic checks in place when the metadata is
unknown. Tensor contents and hardware availability require execution.

## Evidence

Use positive and negative fixtures for each boundary. Compare native execution
with and without proved checks against MIR on runnable cases.
