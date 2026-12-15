# ADR-0202: Contracts for the core library modules

Status: Accepted.

## Context

ADR-0238 gave library functions contracts and covered `random`'s secure
functions, `numbers`, `collections`, `simd` and the prelude traits. The core
runtime modules were left: `time`, `sync`, `io`, the members of
`random.Rng`, and the `Array` and `tensor` members whose shapes the verifier
did not follow. `aura verify --std time` had a failed function, and a
caller of `DateTime.month()` or `rng.next_int(1, 7)` could prove nothing
about the result.

## Decision

- **`time`.** The host helpers get contracts in `std/contracts/time.au`:
  the clock reading, the local offset, the parts of a `Duration`, and the
  parts of a parsed instant are inside their ranges. `DateTime` states its
  range as class invariants: Unix seconds of the years 1 to 9999,
  nanoseconds from 0 to 999,999,999, and an offset inside one day. Every
  field method states its range as an `ensures`, and the calendar helpers
  state theirs as `requires` and `ensures`, so `aura verify --std time`
  proves them. `DateTime.add` is `@trusted`: its `assert` traps by design
  when the result leaves the years 1 to 9999. Outside the library, the
  verifier assumes the invariants of every `DateTime` it makes up, such as
  one a loop carries: other modules cannot write its private fields, and
  every construction checks them. The same holds for any standard library
  class with invariants.
- **`random.Rng`.** Its members are compiler builtins with no host
  signature, so their contracts are part of the verifier
  (`verify_random.rs`): `next_int(lo, hi)` needs `lo < hi` as a library
  precondition and gives `lo <= result < hi`; `next_float()` gives
  `0.0 <= result < 1.0`; `shuffle` keeps the list's length and leaves its
  order unmodeled.
- **`sync`.** `Map.len` promises a length of at least 0. `Mutex`, the
  atomics and the other `Map` members return what other tasks wrote, so
  they have nothing to promise.
- **`io` and the prelude.** `io.write`, `flush` and `read_line` return a
  `Result` with no number in it, so no clause the verifier models applies.
  The prelude's `Add` impls cannot state `result == self + rhs`: the clause
  would overflow where the body traps. Both stay without new contracts.
- **`tensor` and `Array` members.** `verify_members.rs` gives the shapes of
  tensor `permute`, `slice`, `expand`, `softmax` and `log_softmax`, and of
  Array `permute` and the reductions along one axis. Each run-time check
  is a library precondition (ADR-0239). `min`, `max` and `mean` of a
  tensor also check that there is an element to reduce, which the model
  of phase 3 left out although the runtime traps on it.

## Consequences

Callers of the time fields, `Rng`, and the modeled members prove range and
shape facts they could not before. A `DateTime` construction checks three
invariants at run time. The model of a member stays as narrow as its
run-time check: the dtype rules of tensor members and the device rule of
`to_float64` are not modeled, so the casts stay unmodeled.
