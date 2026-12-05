# Library Contracts

Item C2 of the 2026-12-05 work split. Before this change `aura verify`
knew nothing about the result of a library call.

## What changed

- Host functions take contracts from `std/contracts/<module>.au`
  (ADR-0238). `random`, `numbers` and `collections` have files today.
- The std Aura sources of `numbers`, `collections`, `simd` and the prelude
  carry contracts. `aura verify --std all` reports no failed function:
  numbers 90 proved and 18 runtime-checked, collections 41 proved,
  27 runtime-checked and 1 trusted (`SortedMap.len`), simd 56 proved and
  40 runtime-checked.
- A library `requires` or `Array`/`tensor` member rule that a call does
  not prove leaves the caller runtime-checked (ADR-0239). Agreed with the
  C1 thread, which uses `Obligation::is_written()` for build verification.

## Left out

- `iter`: the protocol traits and the generator handle have nothing
  provable to state.
- Collection preconditions such as `Deque.at`: a clause cannot call
  `self.len()` unless it is a `spec` function.
- Float SIMD `splat`, `min` and `max` (NaN), SIMD `load`/`store` (lowered to
  element accesses before the verifier sees them).

## Verification

`cargo test -p aura-compiler --lib` with the new `verify_library_tests` and
`host_contracts_tests`; the two `random` run-fail fixtures now expect
`AU4009` at the contract file line, in both backends.
