# Checkpoint 77: Proof Stability Report

Decision: [ADR-0244](decisions/0244-proof-stability-report.md).

## Interface

`aura verify --stability` sets `verify::Options::stability`. After a
function's statuses are known and cross-checked, `verify_stability.rs`
`stability()` takes the checks the solver proved (not the built-in engine,
not examples) and asks each of `VARIANTS` in order on its own persistent
solver (`stability::Slots`): seed 0 full limit (baseline), seeds 1, 2, 3
full limit, seed 0 half limit. `smt::Solver::start_seeded` sets
`:smt.random_seed` and `:sat.random_seed`. Checks a variant does not prove
are merged by report key into `Report::unstable: Vec<Unstable{obligation,
variants}>`. `Report::diagnostics()` adds an `AU5165` warning for each.
The CLI summary prints `unstable proofs: N (...)`; JSON adds `unstable`.

Runs only with Z3, only for primary functions that are reported, and also
for functions the proof cache answered.

## Error Cases

None: a stability finding is a warning. Solver start failures stop the run
with `AU5103` like any other lane.

## Scope

Not covered: cvc5 options, varying fact order, per-check rlimit sweeps.

## Tests

`verify_proof_steps_tests.rs`: a plain linear proof reports no instability;
a nonlinear `ensures` at a 4 ms limit is proved and reported unstable with
`half the limit` (tolerant of the wall-clock backstop on slow machines).
