# Proved-check removal fixes

Date: 2026-12-15

## Goal

Fix the three compiler findings the proved-check differential tests
(ADR-0248, `scripts/proved-check-diff.py`) recorded as expected failures, so
that `aura build --remove-proved-checks` matches the checked build:

- `wrong-key-after-bounds-removal`: `print({"a": 1, "b": 2}.keys()[1])`
  printed `a`.
- `missing-union-tag-proof`: `match own b:` on `Box[int64] | Box[str] | None`
  failed with AU2999.
- `missing-tuple-union-tag-proof`: `match own pair:` with a
  `(_, str as right)` arm failed with AU2999.

## Work Completed

- Native code walks a list of a dict's keys, values or items by slot
  (`native_codegen_entry_loops.rs`, `native_codegen_key_loops.rs`) and
  ignores the index of the element read. Both passes took any unchecked read
  to be a `for` loop's read. A proof makes `keys()[1]` unchecked too, so the
  walk read the first key. `reads_in_order` now requires the read's index to
  start at `0` in the block that makes the list and to step by one after the
  read, with no other assignment.
- An owned match tests the tag again after it selects an arm, and fails with
  "owned pattern payload changed after selection". The verifier proves that
  recheck, and removal turned the branch into a jump. The payload take that
  follows relies on the branch as its tag proof, so MIR validation refused the
  module. `remove_proved_checks` now keeps a branch on a union tag test.

## Verification

- Unit tests: `a_read_at_a_proved_index_is_made`,
  `a_walk_needs_an_index_that_starts_at_zero_and_steps_by_one`,
  `a_keys_copy_read_at_any_other_index_keeps_the_copies`,
  `removing_proved_checks_keeps_the_owned_match_tag_tests`. Each fails
  without its fix.
- The three reproductions build and print the checked output.
- The differential suite's expected-failure tables are empty.

## Follow-Up

None.
