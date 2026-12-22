# ADR-0297: Sorting With A Compare Function

Status: Accepted.

## Context

`list.sort` and `sorted` accepted a natural order or a `key` function. Some
orders are easier to state as a comparison of two elements, such as a
descending numeric order or a domain rule with several tie-breakers, and
some element types have no order at all.

## Decision

`list.sort(*, compare=..., reverse=false)` and
`sorted(values, *, compare=..., reverse=false)` take a function of two
shared elements that returns `int64`: negative when the first sorts first,
zero for a tie, and positive otherwise. The element type needs no order.

- The sort is a stable merge sort. It computes the final positions before it
  moves any element, then permutes once, so a `compare` that traps leaves
  the list unchanged.
- `reverse=true` mirrors the comparison, so ties keep their input order.
- `compare` is keyword-only. It cannot be combined with `key`, `AU2231`. A
  result other than `int64` reports `AU2230`.
- `compare` accepts a named function, a lambda, or a capturing closure,
  under the same rules as `key`.

Both backends lower the sort to MIR: a merge sort over positions that calls
the comparison, then the existing permutation primitive.

## Tests

- `tests/fixtures/run-pass/comparator_sort.au` on both backends.
- `tests/fixtures/check-fail/sort_compare_result.au`,
  `sort_key_and_compare.au`.
