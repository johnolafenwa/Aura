# Core library contracts (C10)

## Goal

Item C10 of the 2026-12-13 split: contracts for the core library modules
`io`, `time`, `sync`, the rest of `random`, the prelude, and the `Array`
and `tensor` members the verifier did not follow. ADR-0202, checkpoint 44.

## Work Completed

- `time`: host contracts in `std/contracts/time.au`; `DateTime` invariants;
  ranges on every field method and calendar helper. `aura verify --std
  time`: 43 of 46 functions proved, 1 trusted (`add`, whose `assert` traps
  by design), 2 runtime-checked, 0 failed. Before: 31 proved, 1 failed.
  `day_of_year` reads the day from the March-based year day; checked equal
  to the old formula for every day of the years 1 to 9999.
- Found and fixed: `time.from_unix_ms(-9223372036854775808)` trapped with
  `AU4002` (`seconds * 1000` overflowed after a floor division). It now uses
  `%` and returns `Err`.
- `random.Rng`: `next_int`, `next_float`, `shuffle` modeled
  (`verify_random.rs`).
- `sync`: `Map.len >= 0`, `@trusted` because the locked `dict` comes from
  shared state the verifier does not follow.
- Tensor `permute`, `slice`, `expand`, `softmax`, `log_softmax`; Array
  `permute`, `ReduceAxis`, `MeanAxis` (`verify_members.rs`).
- Found and fixed: tensor `min`, `max` and `mean` of an empty tensor (or
  along an empty axis) verified as proved but trap with `AU4007`. They now
  carry a library precondition.

## Not Done, With Reasons

- `io`: no clause the verifier models applies to `Result[None, Error]` or
  `Result[str | None, Error]`.
- Prelude `Add` impls: `ensures result == self + rhs` cannot be proved,
  because the clause itself overflows where the body traps.
- Tensor casts (`to_float64` traps on devices without float64; casts of
  `bool` tensors fail), `argmax`/`argmin` (dtype rule), `cat`, `where`,
  `index_select`, layers; Array `choose` and casts. Each needs a dtype or
  device fact the shape model does not carry.
- `DateTime.sub` stays runtime-checked: `Duration` arithmetic is not
  modeled.

## Verification

- `cargo test -p aura-compiler --lib tests_core_library`: 8 tests pass.
- `aura verify --std time` and `--std sync`: no failed function.
- `aura bench` on calendar fields and `add`, before and after: see the PR.
