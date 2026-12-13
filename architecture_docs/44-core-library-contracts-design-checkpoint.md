# Checkpoint 44: Core Library Contracts

## Interface

- `crates/aura-compiler/std/contracts/time.au` holds the `time` host
  contracts and is listed in `SOURCES` of `host_contracts.rs`.
- `std/time.au` gives `DateTime` three invariants and every field method an
  `ensures`. `local_seconds` and `local_days` are not public, so they
  restate the invariants they need as `requires`. `march_day_of_year`
  requires the era year that `year_of_era` gives, which `year_of_era`
  states as an `ensures`.
- `std/sync.au`: `Map.len` is `@trusted` with `ensures result >= 0`.
- `verify_random.rs`: `Exec::rng_member` models `RuntimeOp::Rng`. The
  `CallTarget::Runtime` arm of `Exec::call` skips `havoc_writebacks` for
  `Rng.shuffle`, which writes its list back itself.
- `verify_members.rs`: `more_tensor_member` (`permute`, `slice`, `expand`,
  `softmax`, `log_softmax`), `oblige_reduced_elements` (tensor `min`,
  `max`, `mean`), `permuted` (shared by tensors and Arrays) and
  `reduced_along` (`ArrayOp::ReduceAxis`, `ArrayOp::MeanAxis`).
- `Exec::assume_library_invariants` (also in `verify_members.rs`), called
  from `fresh_at` for every fresh record: an object of a class from a
  standard library root module other than the function's own holds the
  class's invariants. Without it a `DateTime` that a loop carries lost
  them, and `aura build` stopped user code at the call of `add`.

## Error Cases

Each member check is an `oblige_library` requires: unproved, it leaves the
caller runtime-checked; shown broken, it reports a counterexample. A list
argument that is not a literal of at most 8 elements leaves `permute` and
`expand` unmodeled.

## Scope

Not modeled: tensor casts (dtype and device rules), `argmax` and `argmin`
(dtype rule), `cat`, `where`, `index_select`, `one_hot` and the layers;
Array `choose` and casts; the elements of every modeled member. `io` and
the prelude get no new contracts.

## Tests

`verify_core_library_tests.rs`: time fields reaching callers, time
contracts no stronger than the runtime, `Rng` contracts and their limits,
tensor and Array member shapes and their broken calls, and `time` and
`sync` keeping their contracts.
