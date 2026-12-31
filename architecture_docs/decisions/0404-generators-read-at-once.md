# ADR-0404: Generator expressions a builtin reads at once become loops

Status: Accepted. Extends ADR-0298.

## Context

ADR-0298 rewrites a generator expression into `filter` and `map` adapters.
Each item then costs one or two closure calls and a boxed `Step`. The 0.20
speed work gave `sum`, `min`, `max`, `any` and `all` a plain loop, but only
for scalar items from a `range` or a named list. `list(...)` and every
generator over strings, objects or tuples kept the adapters.

## Decision

A builtin that reads its generator expression to the end, or `any` and `all`,
which stop early, records it as a candidate. `sum`, `min`, `max`, `any` and
`all` use the comprehension loop of the scalar form. `list`, `sorted` and
`reversed` read a list comprehension, and `list(genexp)` is the comprehension
itself.

The lazy form still decides whether the program is valid. A module that
checks and has candidates is checked once more with them written as loops,
and that program is the result. If a loop form does not check, the generator
the error is in goes back to its lazy form and the module is checked again.
A check that reports every error uses only the lazy form.

This keeps the meaning of the lazy form:

- A closure that changes its captures is rejected, so no accepted element or
  filter can change the source or a capture. Reading the source in place then
  sees the same items as a copy of it.
- Each item runs its filters and element in the same order in both forms.
- `sum` reports the first overflow only after every item is computed, as when
  the items were collected first.

A `for` loop over a generator expression, and a generator held in a variable
that is read once by a `for` loop or a builtin of the same block, become loops
too. A stored generator first moves to its reader. These run other code
between creating the generator and computing an item, so they also need every
local the generator reads to be one that nothing changes. The checker records
which generators qualify, and the same second check and fallback apply. A loop
target that has the name of another local in the function is renamed.

A generator function whose items are instances of a class of its module gets
a frame, as one that yields numbers does. The frame pass accepted it before,
but discarded the result unless another form in the module needed classes.

An iterator source stays lazy. So does a `range` whose step is not a positive
literal, because a zero step must fail where it does now.

## Consequences

- A module with such a generator is checked twice. A module without one costs
  nothing more.
- A trap in an element names the function that holds the generator, without
  the adapter calls in its call chain.
- A generator held in a variable keeps the adapters when it has more than one
  use, is passed to another function, or reads a local that changes.
