# YAML Module

The `yaml` module reads YAML 1.2 core documents as `json.Value`. Pass a
loaded value to `json.decode[T]` to decode a class that implements
[`json.Codec`](/manual/json#derived-codecs).

<<< ../../examples/formats/yaml_documents.au{aura}

| API | Signature |
| --- | --- |
| `yaml.load` | `load(text: str) -> Result[json.Value, str]` |
| `yaml.load_all` | `load_all(text: str) -> Result[list[json.Value], str]` |
| `yaml.dump` | `dump(value: json.Value) -> Result[str, str]` |
| `yaml.dump_all` | `dump_all(values: list[json.Value]) -> Result[str, str]` |

`load` requires exactly one document. `load_all` preserves document order and
returns an empty list for an empty stream. The writers mark each document
with `---` and escape strings so they load with their original value type.

The core schema resolves booleans, nulls, integers and floating-point values.
Quoted and block strings keep their text unless a core tag explicitly selects
a different type. Mapping keys must be strings and must be unique. Custom
tags return an error.

Anchors and aliases share a stream-wide expansion budget. Recursive aliases
return an error. The codec also limits nesting to 128 levels, input and output
to 64 MiB each, and expanded values to 262,144 nodes. Errors include a line
and column when the parser has a position.
