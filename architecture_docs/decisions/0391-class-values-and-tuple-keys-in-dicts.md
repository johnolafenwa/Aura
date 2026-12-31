# ADR-0391: Class values and tuple keys in dicts are used in place

Status: Accepted.

## Context

[ADR-0390](0390-unboxed-dict-entries-and-cut-text.md) covers dicts whose
values are tuples of scalars. Two common forms stayed slow:

- `stats[key].count += 1`, and `match mut stats.lookup(key)` with a class
  value, took a box for the object and went through the runtime for each
  field;
- a tuple key such as `(row, column)` was built as a box for each lookup,
  compared through the box, and released.

## Decision

- A loan of a dict entry that holds a class asks the runtime once for the
  object's block. Fields are then read and written at their offsets, as for
  an object in a list or a field. This holds for the loan a dict test makes
  and for one made by `table[key].field`.
- The loan falls back to the runtime for each field when the object has no
  such block: a dict shared with another task, or an object some other code
  stored field by field.
- A tuple key is passed to the runtime as one word per element. The runtime
  hashes and compares the words without building a tuple. It builds one only
  when an insert adds the key.
- A key of more than eight words, or with an element that is not a number or
  a boolean, keeps its box.

Hashing words gives the same SipHash value as hashing the boxed tuple, so
both forms find the same entries.

## Consequences

- No source change is needed, and no program's output changes. A missing key
  is reported with the same text and position.
- `dict[key]` with a tuple key and `key in set` share one runtime entry point
  each with every tuple shape. New scalar kinds must be added to the function
  that hashes the words and to the one that hashes the boxed tuple.

Completion: the `dict_class_values_update_in_place` and
`tuple_keys_are_looked_up_unboxed` run-pass fixtures and the
`dict_loan_missing_tuple_key` run-fail fixture. Measurements are in the
[work note](../../work/2026-12-31-csv-and-dict-speed.md).
