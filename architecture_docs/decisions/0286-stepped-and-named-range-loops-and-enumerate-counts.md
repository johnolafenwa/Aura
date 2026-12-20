# 0286. Stepped and Named Range Loops and Enumerate Counts

## Context

Making the book and examples pass strict verification turned up three
false failures, each reported with a fake counterexample:

- In `for i in range(0, len(xs), 4)`, the target had no upper bound, so
  `xs[i]` failed. A counter's bound was only kept when it stepped by one.
- `range(stop=3)` did not bound its target, while `range(3)` did. A
  named argument sent the loop through a `Range` value instead of the
  counted loop.
- The count of `enumerate(xs, start=1)` never proved, even over a
  literal list. It was computed at the top of each pass, before the
  element lookup that shows the position is inside the iterable.

## Decision

- A counter whose only write adds a positive literal `k`, right after a
  test that it is below a bound the loop does not write, ends each pass
  at most `k - 1` past that bound. The verifier assumes this for stepped
  counters, kept apart from step-one counters, because the facts for
  lists that grow with a counter count one step per pass.
- A `range` call takes the counted loop whenever each argument stands in
  its positional place, named or not: `range(stop=n)`,
  `range(0, stop=n)`, `range(start=a, stop=b, step=4)`. A named argument
  out of place keeps the `Range` value, so evaluation order never changes.
- `enumerate` computes its count once every iterable has an element at
  the position, just before the body runs. The count therefore never runs
  for the position past the end.

## Consequences

These loops now prove with no annotations. A read past the stop still
fails. The `enumerate` count no longer traps one position after the
last element when `start` is near the `int64` maximum. That trap could
only fire past the end and never matched a value the program saw.
