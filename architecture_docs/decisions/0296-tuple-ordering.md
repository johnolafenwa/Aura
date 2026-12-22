# ADR-0296: Tuples Order Lexicographically

Status: Accepted.

## Context

Tuples had equality but no order, so a multi-part sort key needed a
nominal type with an `Ord` implementation or an encoded integer or `str`
key. Python orders tuples lexicographically, and programs ported from it
expect `(score, name)` keys to work.

## Decision

`<`, `<=`, `>`, and `>=` compare two tuples of the same type
lexicographically when every element is an integer, a float, `str`,
`Duration`, or such a tuple. The first pair of elements that are not equal
decides. A tuple that ties on every element is equal, so `<=` and `>=` are
true. A float element compares as it does alone, so a NaN pair is neither
equal nor ordered and decides the comparison as false.

`list.sort` and `sorted` order tuples the same way, recursively, with each
element using its own built-in sort rule: NaN sorts after every float.

Operands of different tuple types report `AU2002`. A tuple with any other
element type, such as `bool`, a list, or a class, reports `AU2003`. An `Ord`
implementation cannot add an order to a structural tuple type.

The verifier models tuple ordering for integer, same-width float, and `str`
elements, recursively. A tuple with a `Duration` element is not modeled and
its comparison stays an open check.

## Tests

- `tests/fixtures/run-pass/tuple_ordering.au` on both backends.
- `tests/fixtures/check-fail/tuple_order_unordered_element.au`,
  `tuple_order_mixed_types.au`.
- `verify_tests.rs`: `tuple_ordering_proves_the_lexicographic_order`,
  `a_wrong_claim_about_tuple_ordering_fails`,
  `ordering_of_tuples_with_durations_is_not_modeled`.
