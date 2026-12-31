# ADR-0440: A derived order sorts by its fields in one call

Status: Accepted. Extends ADR-0297.

## Context

`impl Ord for Release` without a body orders a class by its fields, first to
last. A sort of such a class ran the merge sort that generated code uses for any
order a program writes: one call of `lt` for each comparison, each of which
followed the element's box, its block and the boxes of its texts. The
`trait_derived_order` feature test ran 10.5 times as long as Rust.

## Decision

- When the compiler wrote the `Ord` implementation, and every field is an integer
  of at most 64 bits, a `bool`, a float, a `str`, or a class of such fields whose
  order is derived too, `sort()`, `sorted()` and a sort by a key of the class ask
  the runtime for the sorted positions in one call. The call names the fields by
  kind and path, such as `i:major,s:owner.name`.
- The runtime reads each field once, into a column of words that order as the
  field does. A `str` gives its first eight bytes. The leading columns are packed
  into one word per element, each with only the bits in which its values differ.
  Positions sort by that word, and the columns that do not fit settle its ties.
- The order is the one the derived `lt` gives: NaN after every other float and
  equal to NaN, `-0.0` equal to `0.0`, texts by their bytes. Equal elements keep
  their places in both directions.
- Generated code keeps the merge sort. It runs when the runtime answers that it
  cannot read the elements, for example when a nested object lies in a box of its
  own.
- `<`, `<=`, `>` and `>=` on two `str` values compare their bytes where they lie.
  Before, they took the general comparison of two values.

## Consequences

- No source change is needed, and results are the same. `aura run` sorts through
  the same function.
- A list that keeps its objects in place keeps them there through the sort. The
  merge gave each object a box.
- These still sort with calls of `lt`: a class with an enum, tuple, list, 128-bit
  integer or `Duration` field, a generic class, more than 16 fields, and any order
  the program writes.
- The sort needs a word for each field of each element while it runs, and two more
  for a text.

Completion: the `derived_order_sorts_by_fields` run-pass fixture. Measurements are
in the [work note](../../work/2026-12-31-derived-sorts-and-with-blocks.md).
