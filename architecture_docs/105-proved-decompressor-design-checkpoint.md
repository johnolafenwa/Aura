# A Proved Decompressor

`examples/packages/inflate` is the main verified program for Aura 0.20. The
[manual page](../docs/manual/proved-decompressor.md) says what is proved and
what is not. [ADR-0342](decisions/0342-remove-proved-checks-in-every-module.md)
and [ADR-0343](decisions/0343-verifier-list-building-and-constants.md) record
the compiler changes it needed.

## Modules

| Module | Job |
| --- | --- |
| `fields` | Little-endian numbers |
| `checksum` | CRC-32, sixteen bytes at a time |
| `deflate` | The DEFLATE core: tables, a fast loop, and one careful symbol at a time |
| `gunzip` | gzip members, headers, checksum and length |
| `unzip` | The zip directory, stored and deflated entries |
| `main` | The command-line program |

## Shape of the Core

The fast loop runs while eight input bytes and `SLACK` output bytes are left.
It stops before a symbol it cannot settle with one read of each table, and
`one_symbol` takes that one. The fast loop has no error path.

The fast loop reads and writes its lists only by index and passes no list to a
call. Native code then keeps the list's address and length in registers, and
LLVM joins eight byte reads into one.

## Where It Is Checked

- `crates/aura/tests/packages.rs` proves the package at `strict`, runs two of
  its tests, and compares 2,000 inputs with the library's `gzip`, with and
  without the proved checks.
- `scripts/check_doc_examples.py --verify` proves it and runs all its tests.
- `benchmarks/cross_language/gunzip` checks its output and measures its speed.

## Gaps Left

- Correct output is tested, not proved. A proof needs a specification of
  DEFLATE as `spec def` functions.
- zip64, encrypted and multi-part archives are refused.
