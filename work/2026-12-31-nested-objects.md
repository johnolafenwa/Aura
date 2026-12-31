# Objects Inside Objects

Several slow patterns from the tokenizer and the Rust comparison programs came
from one cause: generated code copied an object to use it when another object
or a list held it. The design is in
[checkpoint 119](../architecture_docs/119-nested-objects-design-checkpoint.md),
with ADR-0395 to ADR-0398.

## Measurements

The first five rows ran for 100,000 accesses. The dictionary row is 8,000
inserts. "Before" is the Codex branch at `9205352f` or, for nested lists, this
branch before that change. Runtime builds differ between some rows, so read
the ratio as a size, not a number.

| Pattern | Before | After |
| --- | ---: | ---: |
| `contacts[c].points[k].impulse = v` | 70 ms | 0.3 ms |
| the same with a read of the element first | 326 ms | 0.5 ms |
| `solve(contacts[c])`, a `mut` parameter | 161 ms | 0.8 ms |
| `self.data[i]`, an `Array` field | 11.8 ms | 0.2 ms |
| `self.data[i] = v` | 28.7 ms | 0.1 ms |
| `bodies[i].pos.add(v)`, 20,000 calls, debug runtime | 10.5 ms | 0.02 ms |
| insert into a dictionary of objects in a field | 5.2 s | under 10 ms |

## Generic Classes in Fields

A generic class with its type arguments has a layout, so an object such as a
`Deque[int64]` in a field is lent where it lies too. A call through the field
then costs what a call on a parameter costs. For 200,000 calls:

| Call | Before | After | On a parameter |
|---|---|---|---|
| `room.times.push_back(i)` | 57.8 ms | 14.3 ms | 14.4 ms |
| `room.times.len()` | 138 ms | 78 ms | 76 ms |
| `room.prices.set(...)` and `.len()` on a `SortedMap` | 242 ms | 114 ms | not measured |

The runtime finds the layout of an object in a field by its type. It looked
by class name before, which found the first use of a generic class only.

## What Did Not Work

- Asking the lending pass for the new lends: it plans lends of whole fields
  that a call may empty, and an inline object is never empty. The pass after
  validation has its own rules.
- Rewriting every element loan. Rows of a list of lists have table forms that
  match the MIR of a direct append, so those loans stay as they were.

## Found on the Way

- `aura check` accepted four kinds of program that `aura build` refused
  (ADR-0398).
- The first runtime write into a list of records moved the list to boxed
  values for good. Any program that missed one fast path paid for it in every
  later access.
- After a failure in a `mut` call on an inner object, a drop hook of the outer
  object sees the inner object as it was before the call. The interpreter
  shows the partial change. The Codex branch does the same.

## Left

- Unions in fields are copied for each call.
- Calls on a `Deque` still cost more than on a list, wherever it lives. `len`
  takes about 380 ns, because it asks the host store through a boxed value.
- `int128` and `uint128` wrapping operations call the runtime.
