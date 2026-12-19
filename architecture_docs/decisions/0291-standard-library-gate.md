# ADR-0291: The standard library is proved or trusted

Status: Accepted.

## Context

Phase 8 of the proof-driven plan asks that the standard library be proof
first. Before this record, about 555 public library functions had no
contract and 160 functions were runtime-checked. Library `ensures` clauses
were also checked on every call in every build, so contracts on hot
functions such as `Deque.push_back` or `Tensor.relu` made small programs up
to 70% slower.

## Decision

`aura verify --std all --strict` is the library gate, and a CI workflow
runs it on every pull request and on `main`. It fails when a function of an
Aura-source library module is failed or runtime-checked (`AU5240`), or when
a spec lint fires. Every function is therefore proved or
`@trusted("reason")`.

A public function with no contract carries `@allow("missing-contract")`
under a `# no-contract: <reason>` comment. A unit test fails when a library
`@allow("missing-contract")` has no such reason.

A program does not check the `ensures` of a library function that is not
`@trusted`: the gate proves them. Their `requires` stay checked, since
callers are not proved. The verifier's own lowering keeps every clause. A
trusted function keeps its run-time checks, so a hot trusted function states
only cheap clauses, and a member whose shape the verifier's built-in tensor
model already gives callers carries no clause.

## Consequences

Library contracts cost nothing at run time unless the function is trusted.
The gate must pass before a change to a library `ensures` lands, or a
program could rely on a clause that does not hold. The release workflow and
this gate use the same sources, so they cannot disagree. Host functions
keep their run-time contract checks (ADR-0238).
