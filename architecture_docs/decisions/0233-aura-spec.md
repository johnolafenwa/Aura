# ADR-0233: `aura spec` checks contracts without bodies

Status: Accepted.

## Context

The proof-driven workflow writes contracts first. Before any body exists, a
writer wants to know that the contracts can hold, that the examples agree
with them, and that the lints are clean.

## Decision

`aura spec [path ...]` runs the verifier with `Options::spec_only`. For each
function it assumes the entry contract and asks only whether it can hold,
without walking the body. Example functions run in full, since the example
is the body. The lints run, except unused-requires, which needs a body. The
summary counts functions with a `todo` body, examples that agree, contracts
that cannot hold and lints. The run fails on a failed check, a dispute, or a
lint at `--strict`.

## Consequences

- A file of `todo` stubs with contracts and examples can be checked as it is
  written, and `aura verify` takes over once bodies exist.
- `aura spec` shares the verify flags (`--solver`, `--strict`, `--no-lints`,
  `--format json`) and the JSON report shape.
