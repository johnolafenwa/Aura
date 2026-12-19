# Floating-Point Ranges

## Goal

Prove useful bounds for signed floating-point arithmetic, clamps and
conversions while keeping IEEE special values in the model.

## Changes

The verifier bounds magnitudes using constants rounded at the operation's
width. Binary `min` and `max` use the runtime's ordered selection in both
function bodies and contracts. A contract can use `sqrt` and the qualified
math predicates for finite values, NaN and infinity. Float division in a
contract follows the MIR divisor policy.

## Verification

The first test run rejected math predicates in contracts with AU2048.
Seven focused regression tests passed with the changes. They include
both divisor policies, opposite signed zeros and a user-defined method
that must fail the purity check. Four negative checks failed as expected
for NaN selection, rounding, overflow to infinity and an out-of-range cast.

The runnable fixture proved all 17 checks and matched its expected output.
The example proved all five checks and printed 0, 37 and 100. The format and
identity checks passed. Checkpoint 86 records the exact solver comparison.

## Follow-up

Keep the divisor policy test for both MIR modes. Binary selections do not
provide element bounds for a reduction over a collection. Float powers,
floor division and remainders still have no result model.
