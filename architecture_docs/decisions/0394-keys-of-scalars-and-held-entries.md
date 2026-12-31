# ADR-0394: Keys of scalars need no box, and an entry is found once

Status: Accepted. Extends ADR-0390 to ADR-0392.

## Context

Nine feature tests of the Rust comparison suite use a dict, a set or a list in
ways that ran 9 to 31 times as long as Rust:

- a key that is a class of numbers, or a tuple other than one of `int64`s, was
  boxed for every lookup, hashed by a walk over the box, and compared by another;
- `if k in d: d[k] += 1` hashed the key three times, and so did a loop that
  tests, reads and stores;
- `view mut row = table[a]` found the entry again, moved its value into a box and
  stored it back at every use of `row`;
- `list.count` and `list.index` made a value of each element.

## Decision

- **Words.** A key made of at most eight scalars has a list of words: an integer
  or a `bool` is one, a float is its bits with `-0.0` as `0.0`, and an enum
  variant without a payload is a hash of its name. Tuples and classes nest. A key
  hashes as SipHash-1-3 of its words whether it is a box, words in registers, or
  the bytes of an object, so each form finds the others. A class layout keeps a plan of where its words lie. The
  hash stays keyed. Any other key takes the walk, as before.
- A key is boxed only when it goes into the collection. Equality compares
  the values: two keys that share words but not types are different.
- **One probe.** A collection remembers the slot it found last, and compares that
  key before it hashes. Generated code uses one probe for a `k in d` test and the
  read, loan or update that follows it, also when the dict is a field.
- **An entry that is viewed is held.** Where a mutable loan of an entry is edited
  as a list, dict, set or object, its value moves into a local when the loan
  begins and back when it ends. A loan of an entry inside it does the same.
- While the value is out, its entry holds nothing, and no other name can reach the
  dict. A failure or a cancellation can. The task keeps a list of open entries, and
  moves the values back before any `with` exit or drop hook runs.
- **Reads in place.** Two forms are rewritten before code is generated. A `match` on `d.get(k)` with a
  tuple of numbers becomes a test and a read. `d[k] += x` with an `int64` value
  becomes a read and a write through one loan. Errors and their places are the
  same.
- **`list.count` and `list.index`** compare the elements in the form the list
  keeps them, several at once for numbers.
- The element types of a tuple of scalars are made once per process.

## Consequences

- No source change is needed, and results are the same.
- A loan stays as it was when a `try` can leave while it lives, in the body of a
  generator, and when it is shared.
- A tuple key in a collection still has an allocation of its own.
- `aura run` uses the new hash and the remembered slot, and none of the rest.

Completion: the `dict_entries_held_while_viewed`, `dict_entries_read_in_place`,
`dict_keys_of_numbers_and_objects` and `list_count_and_index_by_kind` run-pass
fixtures. Measurements are in the
[work note](../../work/2026-12-31-dict-keys-and-entries.md).
