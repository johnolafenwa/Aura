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
- The differential tests gained `whole_conditions`, and
  `build_verification.rs` a program that must still stop at a `requires`.
- Manual, book and changelog. The removal counts in the book are those of
  the new build.

## Results

| Program | Before | After |
| --- | ---: | ---: |
| Payments ledger, 50,000 payments | 2,430 ms | 14 ms |
| Gzip decompressor, instructions | 1,577.3M | 1,475.2M |

- The ledger states a `forall` invariant, `old(...)` copies and a recursive
  `spec def`, all proved. The times above are
  one run each. The benchmark now makes 1,000,000 payments, which take 21 ms
  in Aura, 17 ms in Rust and 725 ms in Python, the median of five runs.
- Of the 34 older cross-language programs, 33 give the same machine code as
  0.19.0. The other, `sort_records`, runs 0.2% fewer instructions, because
  its imported module now loses checks too. Those programs state almost no
  contracts.

## Verification

Builds with and without the checks behaved the same in the full comparison on
Linux (880 programs), macOS (877) and Windows (875). Each run removed about
5,500 checks.

## Follow-up

- An invariant check that the verifier adds where a value enters a queue or
  a shared cell stays in the program.
- One unproved use of a function keeps its entry checks for every caller. A
  second copy of the function without them would help such programs.
