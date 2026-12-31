# CSV parsing and dict updates

## Goal

Two programs of the Rust comparison suite, `csv_report` and `hash_join`, took
about eleven times as long as ordinary Rust on 0.19.0. Find the general
causes and fix those. The benchmark programs did not change, and dict keys
keep SipHash.

## Result

Medians of seven runs in milliseconds, all from one session on a shared
four-core x86-64 Linux host. Outputs matched. Timings on this host can vary
by half from run to run, so read the ratios as rough.

| Program | 0.19.0 | 0.20 before | Now | Ordinary Rust | Expert Rust |
| --- | ---: | ---: | ---: | ---: | ---: |
| csv_report, 500,000 rows | 1,036 | 965 | 415 | 97 | 64 |
| hash_join, 3,000,000 orders | 3,648 | 4,230 | 656 | 396 | 114 |

Peak memory for the same inputs fell from 240 to 209 MB for `csv_report`
and from 81 to 28 MB for `hash_join`. Ordinary Rust uses 21 and 15 MB; its
CSV version streams the rows.

## Causes and changes

[ADR-0390](../architecture_docs/decisions/0390-unboxed-dict-entries-and-cut-text.md)
records the design. In order of effect:

- Tuples in dicts were boxed for each element read and each update. They are
  now read and written in place, one variable per element.
- A dict test and the read after it hashed the key twice. They share a probe
  and one copy of a borrowed key.
- Rows of a nested list were copied for loop bodies that only view them.
- `csv.parse` appended fields a byte at a time. It now reads a record in one
  pass and cuts each field out of the input with one runtime call.
- Large `dict[int64, int64]` lookups touched two tables. The index now holds
  the value.

`match mut table.lookup(row[1])`, with `row` a list inside a list, passed
`aura check` and then failed in `aura build`. An element of a borrowed
collection now lowers to a copy.

## Class values and tuple keys

[ADR-0391](../architecture_docs/decisions/0391-class-values-and-tuple-keys-in-dicts.md)
records the design. Instructions for 100,000 updates of a dict entry, start-up
included:

| Key | Value | Before | Now |
| --- | --- | ---: | ---: |
| `int64` | class | 873.6M | 20.3M |
| tuple | `int64` | 318.7M | 67.2M |
| tuple | class | 1,762M | 62.6M |
| `int64` | `int64` | 24.6M | 24.6M |

`dict.get` copied a list of a program's own enums in full. Collection copies
now share their storage, so reading an entry with 1,000 items takes about
1,500 instructions instead of about a million.

## Checks

The first four lines are for the first part, before class values and tuple
keys.

- 2,083 runtime tests passed.
- 3,474 of 3,476 compiler library tests passed locally. One needs a user
  other than root. One runs every example within a time limit that a debug
  compiler on this host exceeds.
- 1,185 run-pass fixtures were built and run natively. Three differ from
  their expected output in the same way before this work.
- The CSV parser matched 0.19.0's on 84 edge cases, errors and positions
  included. `aura verify --std csv` proves 33 of 33 checks.

The second part, on the combined speed branch:

- 2,110 runtime tests, and all but one of the compiler library tests, passed.
  That one needs a user other than root.
- All run-pass fixtures were built and run natively. The same three differ
  from their expected output as before this work.
- Valgrind found no fault in 1,223 run-pass fixtures. The runtime used the
  system allocator for this check, because Aura's own can hide reads of freed
  memory.

## Remaining

- `csv_report` keeps each field as a boxed `str`. Closing the rest of the gap
  needs cheaper text storage in lists.

## Round 3: request_window and table_group

On the combined branch at 9ac04050c the Rust comparison suite had these two
furthest behind ordinary Rust: 238 times and 57 times. ADR-0392 has the design.

Causes in `request_window`:

- `list.get` and `list.pop` of a small copy class built a boxed copy of the
  record, inside a boxed `Lookup` for `get`.
- `Deque[int64]` used the packed store that the interpreter needs, reached
  through a call, instead of its two lists.

Causes in `table_group`:

- A tuple key read from a parameter or a field was boxed for each lookup, and
  hashing it walked the boxed value.
- `for key, value in d.items()` built a list of boxed pairs first.
- Sorting a list of `int64` tuples compared boxed values.

Medium size, five repetitions, one 4-CPU Intel cloud machine, same output as
Rust:

| Program | Aura | Ordinary Rust | Ratio | Before |
|---|---|---|---|---|
| request_window | 1,107 ms | 106 ms | 10.5x | 238x |
| table_group | 531 ms | 110 ms | 4.8x | 57x |
| csv_report | 431 ms | 96 ms | 4.5x | 3.9x (463 ms against 120 ms) |
| hash_join | 349 ms | 177 ms | 2.0x | 1.9x (377 ms against 203 ms) |

Part of the gain came from merging round 2 and the nested objects thread's
`Deque`. "Before" is the suite run on 9ac04050c, which has neither.

Checks: all 1,247 run-pass fixtures give the expected output except three that
fail only in this cloud setup; 264 fixtures that use lists, dicts, sets and
queues run clean under valgrind with the system allocator.

Left: `Deque.refill` takes its lists out of the fields and puts them back,
`Window` lends its objects one at a time, walking a dict that a task returned
still builds a list, and an insert costs about 1,000 instructions.
