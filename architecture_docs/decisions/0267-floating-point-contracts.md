# ADR-0267: Floating-Point Contracts

## Decision

Use the same ordered comparisons as the runtime for binary floating-point
`min` and `max`. Both select the left operand on an ordered tie, including
opposite signed zeros. They select the right operand on an unordered
comparison. A clamp is a composition of those calls.

Allow the qualified predicates `math.is_nan`, `math.is_inf` and
`math.is_finite` in contracts. Each is a total, read-only test of a
`float64`. A method with the same spelling on a user class gets no exemption
from the purity check.

## Reason

An unordered comparison can change which operand survives a clamp. Selecting
the numeric operand unconditionally would give a false proof for
`max(0.0, x)` when `x` is NaN. Keeping the selected IEEE value also preserves
the sign of a zero for the next operation.

## Consequences

The verifier can use a clamp to discharge the range check of an integer cast.
It still has to exclude NaN and infinity and account for truncation toward zero.
A division checks its divisor when MIR requires that trap. The result model
also covers IEEE division by either signed zero.
