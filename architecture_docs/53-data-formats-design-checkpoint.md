# Data Formats Design Checkpoint

Proposed on 2026-12-02 for the tools and formats integration branch.

| Module | API | Errors and limits |
| --- | --- | --- |
| CSV | Use `csv.reader` with an owned `fs.File`, or use `csv.parse` for text. `Reader.read_header` and `read_dict` pair names and fields. `csv.write_row` and `stringify` accept an optional dialect. | Return a typed error with the record's line and column for malformed quotes, invalid dialects and header mismatches. Preserve I/O errors. Buffer one record and one input chunk. |
| YAML | `yaml.load` and `dump` use `json.Value` for a single document. `load_all` and `dump_all` handle streams. Pass a document to `json.decode[T]`. | Return parse or representation errors with a position where available. Bound nesting and alias expansion. Reject mapping keys that cannot be represented as strings. |
| XML | Use `xml.reader(own fs.File)` to pull start, end and text events with attributes and namespaces. Parse to a tree for direct-child path queries and write escaped XML. | Return syntax, I/O and unsupported document type errors. Disallow DTDs and external entity loading. |
| TOML | Parse and dump recursively typed values. Distinguish offset date-time, local date-time, date and time. Keep the string-map helpers. | Report malformed documents and invalid date values on output. Bound nesting before walking a value for output. |

CSV supports distinct printable ASCII delimiter and quote bytes. XML tree paths select
elements by name. Arbitrary XPath and schema validation are outside this scope.
YAML custom tags and TOML preservation of comments and input formatting are
outside this scope.

The original work staged the Rust codecs while the native host table was
reserved. The import follow-up uses the approved additions at the end of
`host_builtin_entries!` in `crates/aura-runtime/src/native_runtime.rs`.
Each native executable links the host entries it calls.

## Design Records

- [CSV Readers And Writers](decisions/0184-streaming-csv-records.md)
- [YAML Documents](decisions/0185-yaml-core-documents.md)
- [XML Events And Trees](decisions/0186-xml-events-and-trees.md)
- [TOML Values](decisions/0187-toml-values.md)

## Publishing The Staged Formats

The import follow-up publishes the YAML, XML and typed TOML APIs using the
existing host-call interface. Each format gets its own appended native entry
block. The XML reader stores the parser and file in the runtime's managed
handle. The public reader requires an exclusive loan to advance. The example
test runs each format through the interpreter and a native executable.

The parser entry points live in `aura-format-codecs`. A standalone native
runtime build compiles that crate outside the runtime's fat LTO unit so the
native linker can drop parser objects and constant pools from executables
that never call them. The compiler enables `interpreter-lto` when embedding
the interpreter so its Rust executable preserves cross-crate references.
