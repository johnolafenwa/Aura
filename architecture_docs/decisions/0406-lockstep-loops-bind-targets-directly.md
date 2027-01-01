# ADR-0406: `enumerate` and `zip` bind their targets without a tuple

Status: Accepted.

## Context

`for i, x in enumerate(items)` built a tuple for each step, boxed each
element into it, and took the tuple apart into `i` and `x`. A step cost
about 290 ns for an `int64` element and 360 ns for a pair from `zip`. The
same loop over a range costs about 1 ns.

## Decision

- A lockstep loop (`enumerate` or `zip`, in a statement or a comprehension)
  over lists and spans reads each length once, before the first step. Each
  step tests the position against those lengths and reads the elements into
  their targets. The checker already keeps the lists from changing during
  the loop.
- A tuple is built only for a target that needs one: a plain name, or a
  pattern with a rest part.
- An element that the body only reads in place is lent from its list, as in
  `for x in items` (ADR-0061). The loan ends before the position advances.
- Sets keep their lookup by position.

## Consequences

- No source change is needed, and no program's output changes.
- A step costs 1 to 2 ns for numbers, small classes and rows, and about 5 ns
  for `str`.
- An element that is itself a tuple is still boxed, here and in
  `for x in items`. A step over a list of tuples costs about 170 ns.
