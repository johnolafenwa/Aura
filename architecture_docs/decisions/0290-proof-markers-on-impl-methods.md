# ADR-0290: Proof markers on implementation and property methods

Status: Accepted.

## Context

A trait implementation cannot add a `requires`: its contract must follow
from the trait's. `Add for int64`, the SIMD integer lanes and tensor layer
`forward` methods trap on overflow or a bad shape by design, so their status
was runtime-checked with no way to say why. The parser also refused every
decorator in an `impl` block and next to `@property`, so neither
`@trusted("reason")` nor `@allow("missing-contract")` could stand there.

## Decision

A method of an `impl` block may carry `@trusted("reason")`, `@verified` and
`@allow(...)` lines. A `@property` method may carry them on the lines
below `@property`. Any other decorator in those places is still refused.

Inside module `tensor`, a contract clause may call `shape()` and `len()` on
the module's own `Tensor` class, as callers already could on
`tensor.Tensor`, and `aura verify --std tensor` gives the module's own
members the shape model callers get.

## Consequences

The standard library can report every function as proved or trusted with a
reason. A caller of a trusted trait method still has no obligation for its
trap: `a + b` on `I64x4` shows no open check at the call, and the trap stays
inside the library, also under `--remove-proved-checks`. A per-lane model of
SIMD integer operators would give callers that obligation.
