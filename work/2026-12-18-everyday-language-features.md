# Everyday Language Features

## Goal

Remove five common sources of friction for programs written in Python's
style: lazy iterators and generator expressions, sortable tuples, a
comparator sort, run-time f-string widths, and float division by zero
giving infinity or NaN.

## Work Completed

- Tuple ordering for tuples of integers, floats, `str`, `Duration`, and
  nested such tuples, in the checker, both backends, the runtime sort, and
  the verifier. ADR-0296.
- `compare=` on `list.sort` and `sorted`, lowered as a stable merge sort
  over positions followed by one permutation. `AU2230`, `AU2231`.
  ADR-0297.
- Lazy `Iterator` adapters and consumers in `std/iter.au`, and generator
  expressions rewritten onto them in the checker. `AU2232`. ADR-0298.
  MIR call validation for type-parameter receivers now keys on the bound's
  trait arguments.
- Run-time format specs through `MirFormatPart::Dynamic`. `AU2233`.
  ADR-0299.
- IEEE 754 float `/`, `//`, `%` by zero on both backends and in the
  verifier. ADR-0299.
- Checkpoint 94, the manual, the book's strings and iterators chapters,
  diagnostics, and the changelog.

## Verification

- New run-pass fixtures produce the same output on the interpreter and the
  native backend: `generator_expressions`, `iterator_adapters`,
  `tuple_ordering`, `comparator_sort`, `fstring_runtime_spec`.
- New check-fail fixtures for each new diagnostic.
- Verifier tests: tuple ordering proves and a wrong claim fails; a tuple
  with a `Duration` is not modeled; float division has no zero check.
- `cargo test -p aura-compiler --lib` and `cargo test -p aura-runtime
  --lib`; hosted CI on the pull request.

## Follow-Up

- Generator expressions with several `for` clauses.
- `min` and `max` of an iterator collect it, and the verifier cannot then
  prove it non-empty.
- Verifying a function that holds several sorts through `Ord` or
  `compare` can take minutes. This predates this work.
- Elementwise `Array` float division by zero still traps.
- A run-time format spec error reports the file but not the line.
