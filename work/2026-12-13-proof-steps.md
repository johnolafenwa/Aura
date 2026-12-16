# 2026-12-13: Proof steps and the proof stability report

## Goal

Phase 7 of the proof-driven plan (item C9 of the 2026-12-13 split): give
authors ways to show `aura verify` how a check follows, and a report of
proofs that hold only by solver luck.

## Work completed

- `assert cond by hint` and `by:` blocks; hints are lemma-body statements,
  scoped by `ProofStep::Enter`/`Exit` so their facts do not reach later
  checks (ADR-0241).
- `calc:` chains desugared to one proof-only assert per step plus the
  composed conclusion; mixed directions are `AU2048` (ADR-0241).
- `opaque spec def` and `reveal name`; recursive `spec def` with
  `decreases` unfolds by name with no depth limit once the measure is
  proved as an erased obligation (ADR-0242).
- `trigger=` on `forall`/`exists` becomes an SMT `:pattern` (ADR-0243).
- `aura verify --stability`: seeds 1-3 and half the limit on fresh Z3
  solvers, `AU5165` warning, JSON `unstable` (ADR-0244).
- Checkpoints 76 and 77; contracts, verification, diagnostics and CLI
  manual pages; book chapter 11.6 listing 11-22; CHANGELOG.
- Fixed on the way: the AU5172 lint looked up a function's `ensures` check
  by position, which an extra obligation shifted.

## Soundness

- A recursive spec whose `decreases` does not hold (`f(n) = f(n) + 1`)
  used to be able to prove `false` once its equations were added; the
  measure is now proved first and the equations are guarded. Test:
  `recursive_spec_with_a_wrong_measure_proves_nothing`.
- Hint facts stay inside the hint: `by_hint_facts_stay_inside_the_hint`.
- An unrevealed opaque spec proves nothing about its body:
  `opaque_spec_body_is_hidden_until_revealed`.

## Verification

- `cargo test -p aura-compiler --lib`: see the PR for the final result.
- New tests in `verify_proof_steps_tests.rs` (16 pass).
- Manual programs: Gauss sum by induction over `sum_to` 30/30 proved (10
  checks were not modeled before); a loop proving `total == sum_to(i)`
  with in-loop lemma calls proves.

## Follow-up

- Mutual recursion and spec methods with a measure keep the eight-level
  limit.
- Stability does not vary fact order or work with cvc5.
- AU5166 to AU5169 stay free for later proof-step diagnostics.
