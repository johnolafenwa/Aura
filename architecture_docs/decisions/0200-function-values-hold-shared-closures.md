# ADR-0200: A `def` value holds a Shared closure

Status: Accepted. Design: [checkpoint 60](../60-function-values-hold-closures-design-checkpoint.md).

## Context

A closure that captures could be stored only in a `Callable[...]` type.
A field, parameter, element or result written `def(...) -> R` rejected it
with `AU2002`, and that is the first thing users write.

## Decision

A closure converts to `def(...) -> R` wherever it packs into a `Callable`
today, when it is Shared, owns every capture, has Transfer captures, and
captures no shared mutable handle (`sync.Mutex`, `sync.Map`, `Queue`,
`Task`, `sync.Cell`, `sync.Atom`, `sync.AtomicInt`, `sync.AtomicBool`,
directly or inside another type). The last rule reports `AU3008`.

`def` stays Copy and Transfer. A copy shares the environment and counts a
reference; the last copy releases the captures. The environment never
changes after it is made and no capture is shared mutable storage, so no
environment can reach itself and no count can be kept alive by a cycle.

Both backends already copy and drop a function value by its callable
layout, so a stored closure keeps the retain and release points a
`Callable` value had. The direct backend's environment block now counts
references atomically.

## Consequences

- One function type covers named functions and read-only closures.
  Mutable and consuming closures still use `Callable[mut def ...]` and
  `Callable[own def ...]`.
- Copying a `def` value that has an environment costs one atomic
  increment, and its last release one atomic decrement.
- This reverses option A3 of checkpoint 30, which kept `def`
  thin.
