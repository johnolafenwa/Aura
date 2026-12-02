# ADR-0246: Shared tasks across agent evaluation modes

Status: Accepted.

## Context

Aura's proof-driven workflow needs a comparison against plain Aura and
Python. Giving each mode different problems or tests confounds the effect
of asking for contracts and verification.

## Decision

Store one specification and one set of hidden vectors per task. Supply
equivalent signatures and mode-specific instructions. Run every attempt
in a fresh work directory through a command adapter. Score the submitted
function against the vectors and read the public verification report in
proof mode. Keep reference and seeded-bug runs offline in CI.

## Consequences

The suite can compare the same tasks and measure which defects reach tests.
A proved submission can still fail a vector when its contract misses a
requirement. A reference or seeded bug that stops exercising the expected
behavior fails the corpus gate.
