# ADR-0401: Generic, initialized and recursive classes have layouts

Status: Accepted.

## Context

A class kept its fields in a typed block only when it was not generic, had no
`__init__`, and did not hold itself. Any other instance kept them in a map
from name to value. Each field read searched the map and copied the value.
`Heap[Item]` is generic, so a heap of a class with derived `Ord` was about 50
times slower than a heap of integers.

## Decision

- Each concrete use of a generic class has a record of its own, found by its
  full type. `Heap[Item]` and `Heap[int64]` are two layouts.
- An instance that `__init__` builds is moved into its layout when it is
  complete.
- A field whose type leads back to its own class is kept in a box. The other
  fields stay in the block.
- Copying a value shares the storage of the collections in it. The first write
  through either holder copies. A copy that runs out of memory is therefore
  reported at that write, as for a list copied on its own.
- Copies and releases follow boxes inside boxes by recursion for 32 levels.
  Deeper boxes wait in a list of the thread, so the depth of a value does not
  reach the call stack (`native_nested_boxes.rs`).

Classes that wrap a runtime handle, such as `sync.Mutex[T]`, and classes that
a drop hook watches keep their maps.

## Alternatives

- **Recurse for every level.** A linked list of 60,000 nodes overflowed the
  stack when it was copied.
- **Always use the waiting list.** It made shallow copies, the common case,
  slower.

## Consequences

A chain of 200,000 objects can be built, copied and dropped. Aura 0.19
crashed on one.
