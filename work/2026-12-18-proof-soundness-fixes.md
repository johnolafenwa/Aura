# Proof soundness fixes

Date: 2026-12-18

## Goal

Release builds can remove proved checks, so a wrong proof is a memory
safety bug. Fix the soundness problems a review of `aura verify` and the
built-in proof engine found, each with a regression test.

## Work Completed

- Erased proofs must end. A lemma call, a `by` block and a `calc` hint never
  run, so a proof that never ends would establish anything. `sema`
  requires a `decreases` measure on a `lemma def` that can call itself,
  directly or through other lemmas of its module, and on a `while` loop in
  a lemma body or a `by` block (`AU2048`).
- A field write through a `view mut` binding (`view mut a = b; a.n = 7`)
  now updates what the view borrows. The write looked up the loan by the
  whole path `a.n`, missed it, and forgot `a`, which no read uses, since
  reads go through the loan to `b`. Forgetting a view also forgets what it
  borrows.
- A lock block proves the class invariants of the value it puts back, as a
  call proves them of its arguments, and starts from a value that keeps
  them. `Mutex.replace` and the next block assume them.
- An owned `for x in own xs:` loop reverses the list and takes index -1
  each step. The verifier read -1 as a plain index, never in range, so the
  loop body looked dead. It now counts a negative index from the end, as
  the runtime does. Each pass makes the private list one shorter, so a
  counter stepped once a pass grows by at most the list's length; that
  keeps `n += 1` in owned loops (book listings, derived JSON decoders)
  proved. `examples/collections/list_iteration.au` no longer sums `int32`
  values in an owned loop, which nothing bounds.
- A build keeps the checks that evaluate a function's own `requires`.
  The walk assumes the clause on entry, which also says its arithmetic
  does not overflow, so those checks were proved by what they help
  evaluate. A call from a trusted function relies on the run-time check.
- The proof engine computes `gcd` on magnitudes and divides with checks, so
  coefficients near `-2^127` make it give up instead of panicking. Comparing
  two large fractions uses their continued fractions and always ends. An
  `ite` whose branches are a numeral and a real has the sort of the real.
- `crates/aura-proof/examples/z3_differential.rs` generates random queries
  in the engine's fragment and checks each one the engine proves with Z3.

## Verification

- New tests: `sema_tests.rs` (lemma and hint measures),
  `verify_classes_tests.rs::a_field_write_through_a_view_reaches_what_the_view_borrows`,
  `verify_recovery_tests.rs::a_lock_block_hands_back_an_object_that_keeps_its_invariants`,
  `verify_soundness_tests.rs::an_owned_for_loop_runs_its_body`,
  `verify_soundness_tests.rs::an_owned_for_loop_runs_at_most_once_per_element`,
  `verify_status_tests.rs::a_build_keeps_the_checks_that_evaluate_a_requires`,
  `aura-proof` tests for the real `ite` and the `i128` limits.
- `cargo test -p aura-compiler --lib` verify and sema tests,
  `cargo test -p aura-proof`, documentation examples for the pages that
  show lemmas and proof steps.
- The differential generator ran 6.4 million queries against Z3 5.3.3 with
  no disagreement on a proved query.

## Follow-up

- Run `scripts/proved-check-diff.py` over every fixture with a release
  build.
- Add a cargo-fuzz target for the engine's parser.
