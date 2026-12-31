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
- An instance of a generic class in a field, such as a `Deque`, is taken out
  and put back for each call. The cost no longer grows with its size. A
  follow-up lends it in place once generic classes have layouts.
- `int128` and `uint128` wrapping operations call the runtime.
