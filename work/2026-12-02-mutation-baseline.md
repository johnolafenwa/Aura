# Spec Mutation Baseline

Measured on 2 December 2026 with Z3 5.3.3 and Aura source corpus `1535c0c63c29d419726c85fed8939ffa303b8292`.

Overall score **52.85%** with 204 killed and 182 survived.
The run produced 668 mutants across 17 files.
It also found 29 invalid and 253 undecided mutants.
Of the undecided mutants, 251 targeted an original function without a complete proof.
Another 13 candidates for originally open functions were invalid.

## Scope

The search covers `examples/`, `crates/aura-compiler/std/`, and
`crates/aura-compiler/tests/fixtures/run-pass/`. It matches Aura source lines
beginning with `requires`, `ensures`, `invariant`, or `decreases`.
All matching files come from the run-pass fixtures.

```sh
rg -l --sort path -g '*.au' '^[[:blank:]]*(requires|ensures|invariant|decreases)[[:blank:]]+' \
  examples crates/aura-compiler/std crates/aura-compiler/tests/fixtures/run-pass |
  while IFS= read -r file; do
    aura --offline verify --mutate --format json --jobs 4 --timeout 10000 "$file"
  done
```

The run uses every available operator, the default contracted-function
selection and seed, and no mutation cap. Package tests are disabled.
The score divides killed mutants by killed plus survived mutants.
The time includes checking the original functions and running their mutants.

## Results By File

File paths below are relative to `crates/aura-compiler/tests/fixtures/run-pass/`.

| File | Mutants | Killed | Survived | Invalid | Undecided | Score | Seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `callable_field_called_from_method.au` | 9 | 9 | 0 | 0 | 0 | 100.00% | 0.35 |
| `class_drop_lexical_bindings.au` | 21 | 4 | 16 | 1 | 0 | 20.00% | 0.54 |
| `class_invariants.au` | 18 | 0 | 0 | 2 | 16 | n/a | 1.49 |
| `contracts_old_and_spec.au` | 48 | 0 | 1 | 3 | 44 | 0.00% | 41.83 |
| `contracts_recursive_spec.au` | 2 | 0 | 0 | 0 | 2 | n/a | 0.69 |
| `contracts_requires_ensures.au` | 93 | 15 | 14 | 3 | 61 | 51.72% | 16.61 |
| `delegated_contract.au` | 5 | 4 | 1 | 0 | 0 | 80.00% | 0.41 |
| `for_invariants_at_loop_end.au` | 162 | 71 | 84 | 7 | 0 | 45.81% | 37.21 |
| `ghost_locals_are_erased.au` | 13 | 12 | 0 | 1 | 0 | 100.00% | 3.06 |
| `iterator_sources.au` | 44 | 0 | 0 | 3 | 41 | n/a | 10.54 |
| `lemma_calls_are_erased.au` | 22 | 18 | 2 | 2 | 0 | 90.00% | 1.77 |
| `loop_contracts.au` | 82 | 17 | 26 | 6 | 33 | 39.53% | 7.71 |
| `method_and_mutual_decreases.au` | 54 | 16 | 8 | 0 | 30 | 66.67% | 5.26 |
| `quantifier_enumerate_zip.au` | 42 | 17 | 24 | 1 | 0 | 41.46% | 4.35 |
| `recursion_decreases.au` | 28 | 6 | 6 | 0 | 16 | 50.00% | 2.96 |
| `spec_methods_and_trait_refinement.au` | 15 | 15 | 0 | 0 | 0 | 100.00% | 1.11 |
| `trait_contracts.au` | 10 | 0 | 0 | 0 | 10 | n/a | 0.73 |
| Total | 668 | 204 | 182 | 29 | 253 | 52.85% | 136.62 |

## Contracts With Survivors

Ranked by score, then by the number of survivors. A surviving edit shows
that the verifier accepts the changed body. Some edits may preserve the
original behavior.

| Function | File | Killed | Survived | Score | Ensures |
| --- | --- | ---: | ---: | ---: | --- |
| `shout` | `contracts_old_and_spec.au` | 0 | 1 | 0.00% | `len(result) == len(old(s)) + 1` |
| `greet` | `contracts_requires_ensures.au` | 0 | 1 | 0.00% | `true` |
| `ordered` | `quantifier_enumerate_zip.au` | 0 | 1 | 0.00% | None |
| `sorted_pairs` | `quantifier_enumerate_zip.au` | 0 | 1 | 0.00% | None |
| `work` | `class_drop_lexical_bindings.au` | 4 | 16 | 20.00% | `result == 7` |
| `label` | `contracts_requires_ensures.au` | 2 | 8 | 20.00% | `len(result) == 3` |
| `over_dict` | `for_invariants_at_loop_end.au` | 9 | 14 | 39.13% | `result >= 0` |
| `over_enumerate` | `for_invariants_at_loop_end.au` | 9 | 14 | 39.13% | `result >= 0` |
| `over_generator` | `for_invariants_at_loop_end.au` | 9 | 14 | 39.13% | `result >= 0` |
| `search` | `loop_contracts.au` | 17 | 26 | 39.53% | None |
| `main` | `quantifier_enumerate_zip.au` | 15 | 22 | 40.54% | None |
| `over_mut` | `for_invariants_at_loop_end.au` | 13 | 15 | 46.43% | `result >= 0` |
| `over_set` | `for_invariants_at_loop_end.au` | 8 | 8 | 50.00% | `result >= 0` |
| `breaks` | `for_invariants_at_loop_end.au` | 7 | 7 | 50.00% | None |
| `gcd` | `recursion_decreases.au` | 6 | 6 | 50.00% | None |
| `over_list` | `for_invariants_at_loop_end.au` | 16 | 12 | 57.14% | `result >= 0` |
| `inside_with` | `contracts_requires_ensures.au` | 6 | 4 | 60.00% | `result == 2 or result == 3` |
| `is_even` | `method_and_mutual_decreases.au` | 8 | 4 | 66.67% | None |
| `is_odd` | `method_and_mutual_decreases.au` | 8 | 4 | 66.67% | None |
| `through` | `delegated_contract.au` | 2 | 1 | 66.67% | `result == n` |
| `Account.withdraw` | `contracts_requires_ensures.au` | 5 | 1 | 83.33% | `result >= 0`<br>`result == self.balance` |
| `sum_to` | `lemma_calls_are_erased.au` | 18 | 2 | 90.00% | `result == tri(n)` |

## Original Verification

Every original source compiled. Whole-file verification with `--no-cache`
and `--timeout 3000` reported failed checks or unmodeled operations in
some run-pass fixtures. The mutation run
checks the original separately for each target function. A mutant that
compiles stays undecided when its original target has an open check.

| File | Original Failed Checks | Original Unmodeled Checks | Undecided With Open Original |
| --- | ---: | ---: | ---: |
| `callable_field_called_from_method.au` | 0 | 3 | 0 |
| `class_invariants.au` | 6 | 0 | 16 |
| `contracts_old_and_spec.au` | 5 | 2 | 42 |
| `contracts_recursive_spec.au` | 0 | 3 | 2 |
| `contracts_requires_ensures.au` | 4 | 1 | 61 |
| `for_invariants_at_loop_end.au` | 1 | 0 | 0 |
| `iterator_sources.au` | 8 | 0 | 41 |
| `lemma_calls_are_erased.au` | 1 | 0 | 0 |
| `loop_contracts.au` | 1 | 3 | 33 |
| `method_and_mutual_decreases.au` | 6 | 0 | 30 |
| `recursion_decreases.au` | 1 | 0 | 16 |
| `trait_contracts.au` | 5 | 0 | 10 |
