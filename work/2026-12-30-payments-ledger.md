# Proved Payments Ledger

## Goal

A short program for the homepage whose proof fits in one sentence: money is
never created or lost, and no account goes below its limit. It also joins the
tests and the cross-language benchmarks.

## Work Completed

- `examples/proofs/payments_ledger.au`. Class invariants hold the limits. A
  recursive `spec def` is the total, and one lemma proves by induction that a
  payment keeps it. The contract also says a payment moves exactly its amount,
  a refused one changes nothing, and `pay` refuses only when a limit or the
  largest balance requires it.
- The homepage shows the `Ledger` class in place of the `average` example, which
  the README keeps.
- `crates/aura/tests/payments_ledger.rs` proves the program at `strict`, runs it
  on both backends, checks that the homepage matches it, and checks that six
  bugs each break the proof.
- `benchmarks/cross_language/payments_ledger` runs the same ledger in Aura,
  Python and Rust.

## Verification

- `aura verify --strict`: 78 of 78 checks, also with `--engine off`, and
  `--stability` reports no unstable proof.
- `aura verify --mutate --function pay`: 14 of 14 edits caught.

## Findings

- A build that removes proved checks drops the stop for a failed check and
  still computes the condition. Quantified contracts, class invariants, `old`
  copies and recursive specs therefore cost the same with their checks removed.
  The ledger takes about 70 microseconds a payment over 1,000 accounts.
  [Proved checks cost nothing](2026-12-30-proved-checks-cost-nothing.md) fixes
  this.
- A `ghost` local is accepted as a lemma argument in `assert ... by lemma(...)`
  and refused with `AU2048` in the block form `by:` and in a lemma call written
  as a statement.
- `aura lint` reports `AU2279` for every `ghost` local, because it reads the
  name as `ghost name`.
- Module constants are not modeled in contracts (`AU5104`), so the ledger
  repeats its largest balance as a literal.
