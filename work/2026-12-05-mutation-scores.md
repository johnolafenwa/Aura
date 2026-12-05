# Spec Mutation Scores: Stdlib and Examples

Measured on 5 December 2026 with Z3 5.3.3 on the branch of PR #395
(main @ 9dd6ac6a plus the spec-quality work), with the method and command of
the [baseline](2026-12-02-mutation-baseline.md): every operator, the default
contracted-function selection and seed, `--timeout 10000`, no cap, no
package tests. The score is killed / (killed + survived).

## Summary

| Corpus | Files | Mutants | Killed | Survived | Invalid | Undecided | Score |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Standard library (`crates/aura-compiler/std`) | 0 | 0 | 0 | 0 | 0 | 0 | n/a |
| `examples/` | 2 | 76 | 32 | 15 | 3 | 26 | 68.09% |
| Run-pass contract fixtures | 17 | 668 | 204 | 182 | 29 | 253 | 52.85% |
| All | 19 | 744 | 236 | 197 | 32 | 279 | 54.50% |

- The standard library has no function with a contract yet, so it has no
  score. Library contracts are the "Give library calls contracts" work; the
  score is measured again once they land.
- Only two example programs carry contracts. Phase 8 rewrites the examples
  proof first.
- The fixture numbers match the 2 December baseline exactly: the phase 1
  and phase 3 changes and the spec lints did not change which mutants the
  verifier rejects.

## Examples By File

| File | Mutants | Killed | Survived | Invalid | Undecided | Score | Seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `examples/c_library/stats.au` | 46 | 7 | 10 | 3 | 26 | 41.18% | 20.14 |
| `examples/tooling/contract_examples.au` | 30 | 25 | 5 | 0 | 0 | 83.33% | 0.91 |

In `stats.au`, `word_count` survives 5 of 6 decided edits and `divide`
survives 3 of 7: their `ensures` bound the result without stating it.
`sum_of_squares` and `mean` are undecided because their original functions
are not fully proved. The survivors of `contract_examples.au` are edits at
the boundary of `clamp` (`<` to `<=`), which give the same result, and the
`midpoint` edits its loose `ensures` allows on purpose.

## Command

```sh
grep -rlE --include='*.au' '^[[:blank:]]*(requires|ensures|invariant|decreases)[[:blank:]]+' \
  examples crates/aura-compiler/std crates/aura-compiler/tests/fixtures/run-pass | sort |
  while IFS= read -r file; do
    aura verify --mutate --format json --jobs 6 --timeout 10000 "$file"
  done
```
