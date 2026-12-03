# ADR-0185: YAML Core Documents Use JSON Value Shapes

- Status: Accepted
- Date: 2026-12-02
- Design checkpoint: [Data Formats](../53-data-formats-design-checkpoint.md)

## Decision

`yaml.load(text: str) -> Result[json.Value, str]` reads one document.
`yaml.load_all(text: str) -> Result[list[json.Value], str]` reads every document in a
stream. An empty stream contains no documents. The single-document API requires
exactly one document. `yaml.dump(value: json.Value) -> Result[str, str]` and
`yaml.dump_all(values: list[json.Value]) -> Result[str, str]` write explicit
document starts. The writer escapes strings and writes floating-point values
with their YAML core spellings.

Resolve scalars with the YAML 1.2 core schema. Quoted, literal and folded strings
stay strings unless an explicit core tag selects a different type. Reject
unsupported tags, duplicate keys, and mappings with non-string keys. The
schema does not assign timestamps or merge behavior to plain strings.
A decoded document can go directly to `json.decode[T]` for a class that implements
`json.Codec`.

Parse an event stream into an arena. An alias adds a reference to a completed node.
Expansion shares an aggregate budget across the stream. Charge each occurrence
against the node and text limits before allocating its expanded values. Reject
recursive aliases. Bound source size, nesting and serialized output. These limits
match the JSON codec's 64 MiB source and text limits, 128 nesting levels and
262,144 value nodes. Reader errors identify the line and column when available.

Use the pure Rust `saphyr-parser` event parser. Aura supplies a UTF-8 string
at this boundary. The dependency is licensed under MIT or Apache-2.0.

## Native Registration

Publish the compiler declarations and interpreter dispatch in the same change
as these rows in `host_builtin_entries!` in
`crates/aura-runtime/src/native_runtime.rs`.

```rust
owned "yaml::load" => aura_host_yaml_load(crate::format_imports::yaml_load);
owned "yaml::load_all" => aura_host_yaml_load_all(crate::format_imports::yaml_load_all);
owned "yaml::dump" => aura_host_yaml_dump(crate::format_imports::yaml_dump);
owned "yaml::dump_all" => aura_host_yaml_dump_all(crate::format_imports::yaml_dump_all);
```

Register `yaml` in the builtin root matcher, root namespace, registry and
`HOST_BUILTIN_MODULES`. The four functions use the ordinary owned ABI. Add
the same four names to the interpreter's `host_builtin_function` match in
`crates/aura-runtime/src/host_builtins.rs`. Run an interpreter and native fixture
before publishing the module in the manual or examples.
