# ADR-0380: What it takes to say Aura is faster than Rust

Status: Accepted. [ADR-0381](0381-five-hundred-programs.md) raises the counts
and adds a small sample to pull requests.

## Context

The 34 cross-language programs guide speed work, so they cannot also prove
its result. The Rust side was written here and may not be the best Rust.

## Decision

- `benchmarks/rust_suite` compares Aura with ordinary and with expert Rust.
  They are separate claims.
- `bar.json` holds the pass bar, fixed before the first timing. Changing it
  needs a new decision record that shows the results under both bars.
- The headline number comes from fresh programs. The compiler is frozen
  first. Then a published rule and a public random value choose 30 crates, and
  each crate's own example becomes a program. The suite's README has the steps.
- A fresh set is measured with the frozen compiler only, and there is one draw
  for each freeze. Its programs then join the public suite.
- Every loss is published. A failed or missing program blocks the claim.
- A program that mostly runs a Rust library linked into Aura's runtime does
  not count towards the bar.
- The suite never runs in pull request checks.

## Consequences

- A release that makes the claim needs about 30 new programs.
- Anyone can repeat the draw and the measurement. That is why this was chosen
  over hidden programs in a private repository, which others would have to
  take on trust.
- The pool favors popular Rust libraries, so expert Rust is strong in it.
- Until the suite is full, we say "faster than Rust on our benchmarks", and
  name the benchmarks.

Completion: `scripts/test_bench_rust_suite.py` and
`scripts/test_draw_rust_suite.py`.
