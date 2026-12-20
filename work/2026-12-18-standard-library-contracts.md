# Standard Library Contracts (phase 8a)

## Goal

Every function of the Aura-source standard library is proved or trusted with
a reason, every public function has a contract or a written reason why not,
and CI keeps it so. Design: [checkpoint 92](../architecture_docs/92-standard-library-contracts-design-checkpoint.md),
[ADR-0290](../architecture_docs/decisions/0290-proof-markers-on-impl-methods.md),
[ADR-0291](../architecture_docs/decisions/0291-standard-library-gate.md).

## Work Completed

- Contracts across the 23 source modules and their host contract files,
  plus new host contract files for `bytes`, `gzip` and `path`.
  Before: about 555 public functions without a contract, 160
  runtime-checked functions. After: `aura verify --std all --strict` passes.
- 109 public functions carry `@allow("missing-contract")` with a
  `# no-contract:` reason. 39 of them are tensor members whose shape the
  verifier's built-in tensor model already gives callers.
- `aura verify --std --strict` fails on a runtime-checked library function
  (`AU5240`) or a lint; `.github/workflows/std-proofs.yml` runs it.
- `@trusted`, `@verified` and `@allow` on `impl` methods and below
  `@property`.
- Contract clauses in module `tensor` may read its own `Tensor` shapes,
  and `aura verify --std tensor` models its own members.
- Programs no longer check the `ensures` of library functions that are
  not trusted. Small tensor ops had become 70% slower and deque/heap loops
  30% slower from clause checks; both are back to their old times.
- Library bugs fixed: JSON integers that a float field cannot hold exactly
  trapped in `__converts_exactly`; `Complex.sqrt` of NaN + 0i divided by
  zero; `Decimal` exponents near 2^62 trapped with an int64 conversion
  error. Each has a fixture.

## Verification

- `aura verify --std <m> --strict --no-cache` for all 23 modules: exit 0.
- Run-pass and run-fail fixtures that use the changed modules, by native
  run against the old and new library; `.diag` files updated for moved
  library lines.
- `cargo test -p aura-compiler --lib`; new tests in `verify_status_tests.rs`,
  `mir_tests.rs`, `builtin_sources_tests.rs` and `crates/aura/tests/cli.rs`.

## Follow-up

- Found and passed on: an index check inside `for x in own xs` was
  reported proved when out of range (fixed by the soundness thread).
- `(1+1i) / (NaN+0i)` traps with AU4004 where scalar division gives NaN.
- simd `load`/`store` with a negative `at` wraps across the end of the list.
- Compiler gaps in host contract files and clause `match`, listed in
  checkpoint 92.
- A per-lane verifier model of SIMD integer operators, so callers of
  `a + b` on `I64x4` get an overflow obligation.
