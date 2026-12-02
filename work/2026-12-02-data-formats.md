# Data Formats

## Goal

Add CSV, YAML and XML modules. Extend the existing TOML module to preserve
the types of values in a document. Follow [checkpoint 53](../architecture_docs/53-data-formats-design-checkpoint.md).

## CSV And YAML

CSV builds on the existing file and text operations. Its reader, writer and
header dictionary API are available to Aura. [CSV work note](2026-12-02-csv-records.md)

The YAML runtime codec extracts JSON-shaped documents from a bounded YAML
1.2 core stream. Its Aura API needs four native host entries.
[YAML work note](2026-12-02-yaml.md)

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

## Verification

The focused TOML test command reached the missing adapter import before the
implementation. All eight focused TOML tests pass after the change, including
the legacy string-map contract and a document at the nesting limit.
`npm run check:format`, `npm run check:audit` and the eight binary size script
unit tests pass at the TOML staging checkpoint.
