# Proved Checks Cost Nothing

Date: 2026-12-30

## Goal

A release build removed only the stop of a proved check. Its condition still
ran, so a proved `forall`, `old(...)` or recursive `spec def` cost as much as
an unproved one.

## Work Completed

- Lowering for the verifier and for a removing build marks the code of each
  check (`mir_check_regions.rs`). See
  [ADR-0350](../architecture_docs/decisions/0350-proved-conditions-are-not-computed.md)
  and [checkpoint 108](../architecture_docs/108-proved-conditions-design-checkpoint.md).
- The verifier names a stretch when its code only reads and every check in
  it is proved. The build then cuts it out.
- `verify_entry.rs` removes a function's `requires` and entry invariant when
  every use of it is a proved call. See
  [ADR-0351](../architecture_docs/decisions/0351-callers-prove-entry-checks.md).
- A build asks the solver once for two sites with the same question.
- The differential tests gained `whole_conditions` and `trap_requires`.
- Manual, book and changelog. The removal counts in the book are those of
  the new build.

