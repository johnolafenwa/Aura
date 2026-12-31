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
