# Deque Speed

`Deque` kept its values in a store inside the runtime, and each call passed
boxed values to it. It now keeps them in two lists. See
[ADR-0425](../architecture_docs/decisions/0425-a-deque-is-two-lists.md).

## Measurements

One million steps of each shape, on a shared x86-64 Linux host, in
milliseconds. The Rust programs use `VecDeque` and `-O`.

| Shape | Before | After | Rust |
|---|---:|---:|---:|
| Push at the back, pop at the front, 100 values long | 535 | 13.4 | 1.3 |
| Read by position | 438 | 6.6 | 1.0 |
| Push all, then pop all | 535 | 13.1 | 5.0 |
| Breadth-first search over a million nodes | 561 | 21.2 | 10.7 |
| Class objects in a queue in a class field | 344 | 95.7 | 9.6 |
| Text | 1,040 | 77.2 | 9.7 |

The interpreter is faster too: filling and draining takes 1.5 s against 4.9 s.

## What Was Slow

- The store took 200 to 500 ns for each call.
- `pop()` on a list in a class field took 48 ns, and on the same list in a
  local 1.5 ns. A rule kept such lists out of the in-place pop. The runtime
  had since learned to settle a list that got shorter, so the rule only cost
  time.
- A pop from a list of class objects moved the whole list to boxed values.
- `at` built a `Lookup` for each read.

## Defect Found

Two queues with equal values compared unequal when their values had been
pushed to different ends, for booleans, objects, nested lists and tuples.
Numbers and text were right, because the store compared them. Equality and
hashing now read a queue front to back.

## Left

- A pop of an object or a text goes through a general runtime call, about
  45 ns for text and 85 ns for a class with a text field.
- `print` shows the two lists of a queue, so equal queues can print
  differently. This is as before for objects.
- `Heap`, `SortedMap` and `SortedSet` still use the store.
