# ADR-0241: `assert ... by` hints and `calc` chains

Status: Accepted.

## Context

Phase 7 of the proof-driven roadmap (checkpoint 70) adds proof steps: ways
for the author to tell the verifier how a check follows when the solver
cannot find it alone. Before this, the only hint was a lemma call written
as a statement, and its `ensures` stayed a known fact for the rest of the
function. Every later query carried it, which can slow or derail them.

## Decision

`assert condition by hint` and `assert condition by:` plus a block attach
hints to one `assert`. The hints are lemma-body statements: `assert`, `if`,
loops, `ghost` assignments and lemma calls. Sema rejects a hint that
assigns a non-ghost name or returns (`AU2048`). An `assert` with `by` is
proof-only: it is checked by `aura verify` and erased from every other
lowering, so its condition may call `spec def`s.

The verification lowering wraps the hints in `ProofStep::Enter` and
`ProofStep::Exit` MIR instructions. The executor saves its state at
`Enter` and makes the hints' path condition a fresh boolean, so every fact
they add is guarded by it. At `Exit` it restores the saved state and adds
only the `assert` condition. A fact a hint proves cannot reach a later
check.

`calc:` with a first term and one step per line (relation, term, optional
`by` hints) desugars in the parser to one proof-only `assert` per step,
whose message names the step, and a final proof-only `assert first REL
last` that carries the steps as its hints. The chain's relation composes
`==`, `<`, `<=`, `>`, `>=` and `!=`; mixing directions, or `!=` with
anything but `==`, is `AU2048`. `calc`, `by` and `reveal` are contextual
words.

## Consequences

A hint's facts no longer leak into later queries. Every step of a chain
reports on its own line. Proof steps cost nothing at run time, and the
runtime MIR holds no `ProofStep`. An unproved proof-only `assert` keeps
`--remove-proved-checks` from removing any check, as an erased lemma call
does.
