# ADR-0390: Dict entries, viewed rows and cut text are reached without a box

Status: Accepted.

## Context

Two programs in the Rust comparison suite, a CSV report and a hash join,
took about eleven times as long as ordinary Rust on 0.19.0. Neither uses an
odd feature. Their time went into boxes that lived for one instruction:

- a tuple in a dict was copied into a box for each element read, and a new
  box replaced it on each update;
- `match table.lookup(key)` hashed the key for its test and again for the
  entry, and copied a viewed `str` key for each;
- a row of a `list[list[str]]` was copied for the loop body even when the
  body only viewed its fields;
- text cut out of a byte buffer went into a box, then into a `Result`, and
  then into its list;
- `csv.parse` appended each field a byte at a time.

## Decision

- A tuple whose elements are all scalars, and that a function only builds,
  copies, takes apart, or moves to and from a dict entry, is held as one
  variable per element. Its dict entry is read and written an element at a
  time, where the dict keeps it. A tuple used in any other way keeps its box.
- A dict test followed by a read of the same entry makes one probe. This
  holds for `lookup` and for `if key in table: value = table[key]`.
- MIR keeps the copy of a viewed key that a dict test made for the entry loan
  that follows it.
- A row that only shared views read is lent from its list. If the list can
  change while a view lives, the row is copied as before.
- `str.from_bytes(data[a:b])` whose `Ok` arm begins by appending the text is
  one runtime call, which checks the bytes and appends them.
- The index of a large `dict[int64, int64]` holds each value next to its key.
- `csv.parse` and `csv.Reader` read a record in one pass over the bytes. A
  record that is malformed, too large, or cut by the end of a chunk is read
  again a byte at a time, so error positions do not change.

Dict and set keys still use SipHash.

## Consequences

- No source change is needed, and no program's output changes. Each form
  falls back to the boxed path for a dict shared with another task.
- `csv.scan_record` is a trusted library function, listed on
  [What Proofs Trust](../../docs/manual/trust.md). Its contracts are checked
  where it is called.
- Naming an element of a borrowed collection (`key = row[1]`) now lowers to a
  copy. It was lowered as a field of the row, which the backends rejected.

Completion: the `dict_*`, `viewed_rows_*`, `borrowed_rows_*` and
`csv_edge_cases` run-pass fixtures. Measurements are in the
[work note](../../work/2026-12-31-csv-and-dict-speed.md).
