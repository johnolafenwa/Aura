# ADR-0392: `Lookup` results, queue elements and dict walks stay out of boxes

Status: Accepted.

## Context

Two programs of the Rust comparison suite stayed far behind after
[ADR-0391](0391-class-values-and-tuple-keys-in-dicts.md):

- `request_window` keeps copy classes and `int64`s in `Deque`s. Each `at`,
  `get`, `front` and `back` made a boxed instance and a boxed `Lookup`. Each pop
  from a list held in a field did the same through a general call. A `Deque` of
  numbers kept them in a store in the runtime, which every call walked to.
- `table_group` passes a tuple key to a helper function. A parameter was not
  held as words, so each lookup boxed the key and hashed the box node by node.
  A `for key, total in d.items()` loop over tuple keys or copy-class values
  built a list of boxed tuples first.

## Decision

- **`Lookup` in result slots.** A local, or a function result, of type
  `Lookup[T]` is kept as a tag and the words of `T` when `T` is a number, a
  `bool`, a copy class or a tuple of them. The rules are those of `Result`
  slots, and `Missing` takes the place of `Err` with no payload. `list.get`
  fills such a slot from the list's own bytes. A `Lookup` of any other type
  keeps the payload's box, as before.
- **Pops from a field's list.** The runtime still removes the element, because
  generated code must not shorten a list its object will read back. It now
  hands the element over as bytes.
- **`Deque` of numbers and records.** In compiled programs its two lists hold
  the values. The runtime store stays for `aura run`, for `Heap` and
  `SortedMap`, and for a local queue of `int64` that is only pushed and
  popped, whose storage generated code opens once.
- **Tuple keys from any place.** A tuple of at most eight numbers is passed as
  words from a parameter, a field, or a local that a call also takes. An
  insert passes words too, and the runtime makes the tuple only for a new key.
- **One hash for tuples of integers.** A tuple whose elements all fit in
  `int64` hashes as SipHash-1-3 of its words alone, as Rust hashes such a
  tuple. It hashed a kind and a length before each number. Boxed keys and words
  use the same function. Every other key hashes as before, with the same
  per-process random keys.
- **Dict walks.** A loop over `items()`, `keys()` or `values()` walks a snapshot
  of the entries when each part is a number, `bool`, `str`, copy class or tuple
  of numbers. Records are read from the entry.
- **Sorts.** A list of `int64` tuples compares its words where they lie.

## Consequences

- No source change is needed, and results are the same.
- Popping an emptied `Deque` of numbers reports the text of `list.pop()`, as a
  `Deque` of any other type and one never filled already did: `list pop index -1
  is out of bounds for length 0`. The packed stores that the interpreter uses
  say the same. The code, `AU4003`, does not change.
- The rule for which tuples hash as words is in one function,
  `hash_integer_tuple`. A new way to look a tuple up must use it.

Completion: the `deque_numbers_and_records_stay_in_lists` and
`dict_entries_of_records_are_read_in_place` run-pass fixtures. Measurements are
in the [work note](../../work/2026-12-31-csv-and-dict-speed.md).
