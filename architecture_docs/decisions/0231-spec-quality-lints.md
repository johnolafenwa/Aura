# ADR-0231: Spec-quality lints

Status: Accepted.

## Context

A proof shows that code meets its contract. It says nothing about whether
the contract says enough. `ensures result >= 0 or result < 0` is always
proved and promises nothing. Checkpoint 70 makes catching weak specs part of
phase 4, and John's charter decision makes a missing contract a warning at
level `contracts` and an error at `strict`.

## Decision

`aura verify` runs four lints over the entry module's functions: a public
function with no contract (AU5170), an `ensures` that reads only inputs
(AU5171), an `ensures` that holds with the body erased (AU5172), and a
`requires` no check of a proved body needs (AU5173). The erased-body run
assumes the entry contract, gives the result and each `mut` value any value
of its type that its class invariant allows, and asks each `ensures`. The
unused-requires run drops one clause from the entry facts and from its
runtime check, and asks every check again.

Lints report at the severity `Options::spec_lints` gives: off, warning or
error. `@allow("name")` turns one off for a function; a misused `@allow` is
AU2156. A lint is only raised on a proof, so solver limits cannot raise a
false lint.

## Consequences

- A domain restriction the body does not need (`requires amount > 0` on a
  deposit) is flagged by AU5173. Keeping it takes `@allow("unused-requires")`,
  which states the intent in the source.
- The two solver lints cost one extra query per `ensures` and one extra run
  per `requires` of a proved function. Both use the proof cache, and a build
  at level `contracts` can turn them off.
- Diagnostics with warning severity now render as `warning[CODE]`.
