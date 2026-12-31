# ADR-0380: What it takes to say Aura is faster than Rust

Status: Accepted.

## Context

The 34 cross-language programs guide speed work, so they cannot also prove
its result. The Rust side was written here and may not be the best Rust.

## Decision

- `benchmarks/rust_suite` compares Aura with ordinary and with expert Rust.
  They are separate claims.
- `bar.json` holds the pass bar, fixed before the first timing. Changing it
  needs a new decision record that shows the results under both bars.
- The headline number comes from hidden programs. They live in a private
  repository. Anyone who works on Aura's speed, person or agent, does not
  read them.
- Hidden results are published without names, as `--redact` writes them. No
  one optimizing Aura is told which hidden program is slow, or why.
- The SHA-256 of the hidden suite's commit is published before it is
  measured. After a release uses the hidden programs, they move to the public
  suite, and new ones replace them.
- Every loss is published. A failed or missing program blocks the claim.
- A program that mostly runs a Rust library linked into Aura's runtime does
  not count towards the bar.
- The suite never runs in pull request checks.

## Consequences

- Hidden programs find compiler defects that cannot be reported as they are.
  The author reduces each one to a new, unrelated example first.
- Until the suite is full, we say "faster than Rust on our benchmarks", and
  name the benchmarks.

Completion: `scripts/test_bench_rust_suite.py`.
