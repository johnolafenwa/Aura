# Verification in Every Build (2026-12-05)

## Goal

Phase 2 core of the proof-driven plan (checkpoint 70): `aura build`,
`aura run` and `aura test` verify the program first and stop on a failed
function; `[verify] level = contracts | strict | off` in `Aura.toml`;
`--no-verify`; the bundled solver folder; an engine-only fallback when no
solver is found. Done when a warm build of the largest example package
spends under 1 s verifying and the repository builds at level `contracts`.

## Work Completed

- ADR-0224 (the gate and levels) and ADR-0225 (solver lookup).
- `verify_level.rs`: `Level`, `Setting` (reads `[verify]`), `AU2151`, and
  the stopping diagnostic `AU5151`.
- `verify::Options` gains `written_only` (a `contracts` build drops implicit
  checks after the symbolic run and skips functions with no written check),
  `engine_without_solver` (an absent solver answers `unknown`, so only the
  built-in engine proves) and `cache_undecided` (a build caches undecided
  answers under its own key, so a stopped build does not wait on the same
  limit every run). `Report` gains `solver_missing`.
- `verify_smt.rs` puts the `solver` folder beside the executable, and beside
  the file a link points at, in front of `PATH`.
- `crates/aura/src/verify_gate.rs`: the gate for `build`, `run` and `test`.
  It verifies the entry and each module of the same package the program
  imports; `aura test` verifies only the modules the test files import.
  Warnings `AU5152`, `AU5153`, `AU5154` print in human output only, so a JSON
  run keeps one document on standard error.
- Sweep of all 4,144 `.au` files through the gate at level `contracts`: 170
  stopped. Fixed: the 40 agent-eval `signature.au` stubs use `todo` instead
  of `assert false`; `examples/basics/assertions.au` states `requires`;
  `examples/collections/comprehensions.au` and six benchmarks mark the
  functions whose result checks the verifier cannot prove `@trusted`.
  Backend parity and trap tests in `crates/aura/tests` run with
  `--no-verify`.

## Verification

- Warm gate on `examples/packages/raylib` (five modules): about 0.35 s, of
  which 0.18 s is the front end.
- `cargo test -p aura-compiler --lib verify_level`, the `crates/aura` CLI
  suite.

## Follow-up

- Array and tensor member checks, and std callee `requires`, count as
  written today; the library-contracts work (ADR-0238) marks them as library
  checks. Until then tensor benchmarks, `examples/numbers/array_broadcast_masks.au`
  and three CLI tests stop at the gate.
- The run-pass and run-fail compiler fixtures are run through the library,
  not the gate; 107 of them would stop at `contracts` (traps on purpose, and
  asserts the verifier cannot prove).
- `std/csv.au` holds two internal asserts the verifier cannot prove; std
  modules are not gated when imported.
- Freestanding builds are not gated yet.
