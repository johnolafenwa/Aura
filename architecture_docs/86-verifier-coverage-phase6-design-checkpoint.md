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

### Float Measurements

Keep IEEE floating-point terms in Z3. First try implications on the
magnitudes of rounded results. For example, if `abs(x) <= a` and
`abs(y) >= c` for finite bounds and `c > 0`, then
`abs(x / y) <= round(a / c)`. Compute the bound in the operation's width.
The comparisons exclude NaN and bound the numerator by a finite number.
An infinite divisor gives a signed zero. A zero divisor does not meet the
premise. Check the MIR divisor trap independently. If the bounds do not
settle a goal, use the existing exact IEEE query for proof or refutation.

On Linux x86-64 with Z3 5.3.3, the verifier proved all 17 checks in
`crates/aura-compiler/tests/fixtures/run-pass/verified_float_ranges.au`.
A second Z3 process using exact operations alone proved 13 of those
checks and returned unknown for 4 at the same query limit. The unknowns
were the signed product and quotient bounds and two square root claims.
No check was refuted. Use the following command and count the trace lines
marked `by the second solver`. The second solver receives every proved
check with its original operation definitions. The limit applies to
individual queries. The first path can retry an exact query.

```sh
AURA_VERIFY_TRACE=1 aura verify --no-cache --engine off --cross-solver z3 --timeout 2000 crates/aura-compiler/tests/fixtures/run-pass/verified_float_ranges.au
```

These counts describe one run. Tests check the proofs and counterexamples,
without requiring any query to time out.
