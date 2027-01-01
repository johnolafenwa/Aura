# ADR-0397: Wrapping and saturating arithmetic in generated code

Status: Accepted.

## Context

Only `int64` had wrapping and saturating operations in generated code. Every
other width boxed both operands and called the runtime. Hashes and random
number generators use `uint64` and `uint32` for most of their work.

## Decision

Generated code computes `wrapping_*` and `saturating_*` for every integer
type up to 64 bits, shifts included. A shift count out of range takes the
runtime call, which reports it.

## Alternatives

- **A runtime call with unboxed operands.** It would cost less than a box, but
  the optimizer could not see through it.

## Consequences

`int128` and `uint128` still call the runtime.
