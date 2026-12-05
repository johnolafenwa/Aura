# ADR-0238: Library functions carry contracts

Status: Accepted.

## Context

`aura verify` knew nothing about the result of a library call, so a program
that relied on `random.secure_int(lo, hi)` staying below `hi` could not be
proved. Library functions come in two kinds. Some have Aura source in
`crates/aura-compiler/std/*.au`. Others are host functions the runtime
provides, with a signature and no Aura body.

## Decision

Aura-source library functions carry contracts like any other function.
`aura verify --std <module>` proves them against their bodies, and a test
fails the build when a std module has a failed function.

A host function gets its contract from a body-less declaration in
`std/contracts/<module>.au`. Each declaration repeats the host signature,
carries `@trusted("reason")`, and holds only `requires` and `ensures`
lines. The compiler checks each file with the module imported, compares
parameter names, passing modes, types and result with the host function,
and copies the clauses onto the host declaration. The verifier then uses
them at every call. A contracted host function stops being a bare runtime
forwarder: its wrapper checks the `requires` before the runtime call and
the `ensures` after it, so a broken clause traps with `AU4009` at the
contract file line.

## Consequences

Callers prove facts about library results. A wrong host `ensures` would
make caller proofs wrong; the run-time check bounds the damage. A
contracted host call costs one extra call. Clauses may call only `spec`
functions, so collection bounds that need `self.len()` cannot be stated
yet, and a host `ensures` cannot use `old()`. `random.secure_int` and
`secure_bytes` with bad arguments now trap with `AU4009`, not `AU4003`.
