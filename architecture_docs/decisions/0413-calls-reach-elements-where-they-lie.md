# ADR-0413: Sorts, trait calls and stored functions use elements in place

Status: Accepted.

## Context

Three forms copied an object for each call:

- `sort(key=...)` and `sort(compare=...)` copied each element out of the list
  for each call of the callback;
- a trait method on an element of a list with more than one class went through
  a walk in the runtime, about 300 ns a call;
- `rule.price(x)`, where `price` is a `def` field, copied the function out of
  the object first, about 50 to 90 ns.

## Decision

- A sort lends its callback the elements where the list keeps them when the
  callback borrows its parameters. This holds for named functions, lambdas,
  lambdas that capture values, `lt` of an `Ord` impl, and lists reached through
  a `mut` parameter or a field.
- One call may be lent several elements of one list when each loan is
  read-only.
- A trait method picked at run time is called on the box in the list's slot. A
  `mut self` method qualifies when every candidate leaves the box where it is.
  A method that only reads may also be called through a `mut` loop variable.
- A call of a `def` in a field names the field as its callee when the arguments
  do not name the object. MIR then holds no copy of the function.

## Consequences

- No source change is needed, and no program's output changes.
- A callable value takes its own reference to each object it is passed. This is
  one count up and one down for a call.
- A candidate that may replace its receiver keeps the runtime walk.

Completion: the `classes_sort_where_they_lie`,
`mixed_trait_elements_change_in_place` and
`stored_functions_are_called_in_place` run-pass fixtures.
