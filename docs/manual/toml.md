# TOML Module

Use `toml.parse` and `toml.dumps` for configuration that carries value types.
A document starts with a table of string keys and `toml.Value` entries.

<<< ../../examples/formats/typed_toml.au{aura}

| API | Signature |
| --- | --- |
| `toml.parse` | `parse(text: str) -> Result[dict[str, toml.Value], str]` |
| `toml.dumps` | `dumps(value: dict[str, toml.Value]) -> Result[str, str]` |

`toml.Value` has `String(str)`, `Int(int64)`, `Float(float64)`, `Bool(bool)`,
`Array(list[toml.Value])`, and `Table(dict[str, toml.Value])`. The four date
and time cases are `OffsetDateTime(str)`, `LocalDateTime(str)`, `Date(str)`,
and `Time(str)`. Their payloads hold canonical TOML text. The writer checks
that the text agrees with the selected case.

Both operations limit nesting to 80 levels, including the root table.
Writing a document preserves its values and uses fresh formatting.
`toml.is_valid`, `toml.parse_string_map`, and `toml.stringify_map` retain
their [compatibility APIs](/manual/control-plane).
