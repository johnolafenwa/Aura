# Verifier False Failures

## Goal

Make `aura verify` prove, or leave as a run-time check, the correct programs
it reported as unproved while the book and examples moved to `strict`.

## Work Completed

- `Duration` values are modeled exactly, and each wait checks its duration.
  `control.retry` proves. ADR-0310.
- Checks a builtin or a pattern makes have their own kind, and a decorated
  function with a `requires` runs at `contracts`. ADR-0311.
- A failed `requires` inside a loop the compiler adds is reported at the
  call.
- Stepped ranges, `enumerate(start=)` and division under a `!= 0` test
  already proved on main (ADR-0286).
- Book, examples and `std/time.au` no longer use `@trusted` or
  `--no-verify` for these cases.

## Suspected Defect Found

The check at `Duration.ms` was the only one that could catch a negative wait.
A wait on a `Duration` parameter was reported as proved, and the run stopped
with `AU4001`. The check at the wait covers it.

## Verification

- `verify_builtin_checks_tests.rs` has, for each fix, a correct program that
  proves and runs, and a broken one that stays open.
- `cargo test -p aura-compiler --lib`, `aura verify --std all --strict`, and
  `scripts/check_doc_examples.py --verify`.

## Follow-Up

- `min` and `max` of a list literal are not modeled.
