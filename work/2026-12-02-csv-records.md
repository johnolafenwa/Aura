# CSV Records

## Goal

Read and write UTF-8 CSV in Aura. Support dialect selection, multiline
quoted fields, header-based dictionaries, and record-at-a-time file access.

## Implementation

The `csv` module reuses `fs.File.read_chunk`, `fs.File.write_all`, and the
existing UTF-8 codec. The reader owns its file and keeps one chunk and the
current record in memory. It reports typed syntax, encoding, header, and I/O
errors with physical line and byte column. No runtime dependency is added.

The manual, example, and completion test cover the public API. The design is
recorded in ADR-0184.

## Verification

The record fixture fails on the unchanged 0.18 CLI because it cannot resolve
`csv`. The implemented source module passes the round-trip fixture, streaming
fixture, and contact example on Linux through MIR and native executables.
The streaming test splits a UTF-8 scalar across two reads and checks error
positions and the last empty field.

The builtin compiler build, full local gates, and hosted checks are pending
on the data-formats branch.

The registered builtin CLI test runs the contacts example and streaming
fixture through the interpreter and native backends on Linux. It passes.
The surrounding language-server suite passes all 189 tests.
