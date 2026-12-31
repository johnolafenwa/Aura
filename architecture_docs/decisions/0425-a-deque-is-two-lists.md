# ADR-0425: A Deque is two lists

Status: Accepted.

## Context

`Deque` kept its values in a store inside the runtime for numbers and text,
and in two lists for everything else. Each call on the store passed boxed
values through a general host function. A push and a pop cost about 500 ns
together, against 1.6 ns for Rust's `VecDeque`. Only a `Deque[int64]` that
never left one function had a fast path.

Lists of numbers, text and small classes already lie in memory as Rust's
vectors do, and generated code appends to them and pops from them in place.

## Decision

- **Every `Deque` is two lists**, `left` and `right`. The front half is in
  reverse order, so each end of the queue is the end of a list. The store for
  queues is gone from the runtime and the compiler.
- **When one list is empty, half of the other moves over.** The library
  function `refill` says what that does, one element at a time. Compiled code
  calls one runtime operation for it, which moves the elements in one step and
  keeps their form. A single remaining element is popped where it is.
- **`queue[i]` reads its element as `list[i]` does**, through the library
  function `element`, which compiled code treats as an index.
- **`pop()` works in place on a list in a class field**, and on a list that
  holds class objects side by side. The first was held back for a rule that
  no longer applied: the runtime settles a list that got shorter.
- **Two queues are equal when they hold the same values in the same order**,
  and then have the same hash. Where the halves meet does not count. Before,
  this held for numbers and text only.

## Alternatives

- **A ring buffer in one list.** It needs slots without a value, which a list
  cannot have, and unchecked code to manage them.
- **A faster call into the store.** It would still box each value, and give
  classes and nested lists nothing.
- **A special case for each element type.** The lists already have those.

## Consequences

A queue is as fast in a class field as in a local variable. Other programs
gain from `pop()` on a list in a field, which went from 48 ns to about 4.

`Heap`, `SortedMap` and `SortedSet` still use the runtime's store.

A pop is constant time on average, not in the worst case: the pop that finds
its half empty moves half of the queue.
