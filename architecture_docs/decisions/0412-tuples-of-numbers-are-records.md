# ADR-0412: Tuples of numbers are plain records

Status: Accepted.

## Context

A list of `(int64, float64)` took 190 ns to read an element and 800 ns to
write one, and a function that returned a tuple took 200 to 300 ns. A list of
a copy class with the same two fields took about 1 ns. Generated code kept a
copy class as machine words and every tuple in a box.

## Decision

- A tuple whose elements are all numbers, booleans, or plain records of them
  has the layout of a copy class. Its fields are the positions `0`, `1` and so
  on, in source order.
- The layout is the same in locals, parameters, returns, list elements, class
  fields, unions and closures. Lists keep the elements unboxed.
- The runtime sees such a tuple as an ordinary tuple value. It is boxed only
  where a runtime function takes a value, such as printing.
- Tuples of numbers are compared in generated code, element by element. An
  unordered `nan` makes each ordering false, as
  [ADR-0296](0296-tuple-ordering.md) requires.
- Any other tuple, such as one that holds a `str`, keeps its box.
- A tuple in a dict entry still uses the variables per element of
  [ADR-0390](0390-unboxed-dict-entries-and-cut-text.md).

## Alternatives

A separate tuple layout was considered. It would have needed its own list
form, element loans and return convention, each of which the copy class
already has.

## Consequences

- No source change is needed, and no program's output changes.
- A tuple of numbers passed to a parameter is copied by its words, so a very
  long tuple costs one word an element at each call.

Completion: the `number_tuples_are_records` and `tuple_ordering` run-pass
fixtures.
