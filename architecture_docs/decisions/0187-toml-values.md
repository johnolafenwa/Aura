# ADR-0187: TOML Documents Keep Their Value Types

- Status: Accepted
- Date: 2026-12-02
- Design checkpoint: [Data Formats](../53-data-formats-design-checkpoint.md)

## Decision

Add `toml.parse(text: str) -> Result[dict[str, toml.Value], str]` and
`toml.dumps(value: dict[str, toml.Value]) -> Result[str, str]`. A TOML document
always has a table at its root. Nested values use these variants.

| TOML value | Variant |
| --- | --- |
| String | `String(str)` |
| Integer | `Int(int64)` |
| Float | `Float(float64)` |
| Boolean | `Bool(bool)` |
| Array | `Array(list[toml.Value])` |
| Table | `Table(dict[str, toml.Value])` |
| Offset date and time | `OffsetDateTime(str)` |
| Local date and time | `LocalDateTime(str)` |
| Date | `Date(str)` |
| Time | `Time(str)` |

The date and time variants carry canonical TOML text.

The format keeps its own value type because TOML has date and time literals,
no null, and accepts non-finite floats. The existing TOML parser and serializer
handle syntax. The output boundary validates date and time payloads against their
tags. Both directions limit nested tables and arrays to 80 levels, including the root table. Text formatting
and comments do not round-trip. Keep the three string-map and validation
functions unchanged.

## Native Registration

The runtime codec uses the same owned host argument ABI as the existing TOML
helpers. The compiler and runtime workstream needs these rows in
`host_builtin_entries!` in `crates/aura-runtime/src/native_runtime.rs`.

```rust
owned "toml::parse" => aura_host_toml_parse(crate::format_imports::toml_parse);
owned "toml::dumps" => aura_host_toml_dumps(crate::format_imports::toml_dumps);
```

Publish the corresponding compiler signatures, value enum and interpreter
dispatch in the same change. The compiler tests require each published host
function to have its native entry. The native emitter can then link just the
wrapper that a program calls.
