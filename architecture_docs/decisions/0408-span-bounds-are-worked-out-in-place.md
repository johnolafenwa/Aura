# ADR-0408: Span bounds and positions are worked out in place

Status: Accepted.

## Context

A `Span[T]` argument is a list, a start and a length (ADR-0061). Each slice
made two runtime calls for its start and its stop, and `span[i]` made one
for the position. Each call returned a boxed integer. Passing `data[i:]` on
cost over three times as much as passing `data` and `i`.

## Decision

Generated code works out the start, the stop and the position as `int64`
words. It counts a negative value from the end once and tests the result
against the length. The tests fail for exactly the values the runtime call
rejects. A failing slice or index then makes that call, which reports the
error with its usual code, message and location.

An index is tested against the span's length only. The list is lent for as
long as the span lives, so the range that was checked when the slice was
made still fits.

## Consequences

- Passing a slice costs the same as passing the list and a position.
- `in`, `index` and `count` on a span still make a runtime call each.
