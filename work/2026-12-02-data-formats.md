# Data Formats

## Goal

Add CSV, YAML and XML modules. Extend the existing TOML module to preserve
the types of values in a document. Follow [checkpoint 53](../architecture_docs/53-data-formats-design-checkpoint.md).

## CSV, YAML And XML

CSV builds on the existing file and text operations. Its reader, writer and
header dictionary API are available to Aura. [CSV work note](2026-12-02-csv-records.md)

The YAML runtime codec extracts JSON-shaped documents from a bounded YAML
1.2 core stream. Its Aura API needs four native host entries.
[YAML work note](2026-12-02-yaml.md)

The XML runtime codec reads a file in chunks, resolves namespaces, supports
element paths, and writes escaped text and attributes. Its Aura module requires
an owned reader handle and four native host entries.
[XML work note](2026-12-02-xml-codec.md)

## TOML

The runtime adapter reads and writes typed tables, arrays, strings, integers,
floats and booleans. It keeps distinct tags for the four date and time forms.
It uses the existing locked `toml_edit` parser directly, so a quoted key with
the same spelling as the Serde date metadata remains an ordinary key.
`toml_edit` is available under either MIT or Apache-2.0.

The three existing TOML host functions stay as they are. The new host adapters
are internal until the native host table can claim the new functions.
[ADR-0187](../architecture_docs/decisions/0187-toml-values.md) records the exact
two wrapper rows the compiler and runtime workstream needs to add.
The builtin namespace and the interpreter dispatch can then publish them
together with a native and interpreter parity fixture.

## Default Runtime Build

The staged codecs compile for runtime unit tests and for Cargo builds with
`data-formats-preview`. The default runtime archive omits the staged modules
and the new YAML and XML dependencies. Five compile-fail doctests check that
the staged codec modules are absent from the default Rust runtime interface.
Those doctests and all 35 codec unit tests pass. The preview feature builds
with the workspace lockfile.

## Verification

The focused TOML test command reached the missing adapter import before the
implementation. All eight focused TOML tests pass after the change, including
the legacy string-map contract and a document at the nesting limit.
`npm run check:format`, `npm run check:audit` and the eight binary size script
unit tests pass at the TOML staging checkpoint.

Registered CSV passes interpreter and native CLI tests on Linux. The
language-server suite passes all 189 tests, and the documentation example
gate passes all 1,230 blocks.

The first full runtime run passed 1,808 tests. Two existing tests failed.
The file-cache case fails on both the baseline and the data branch because
the Cloud overlay file system refuses `RWF_NOWAIT`. The blocking I/O timeout
case passed three alternating retries on each build.
