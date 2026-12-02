# ADR-0186: Read XML As Events And Write Trees

- Status: Proposed
- Date: 2026-12-02
- Design checkpoint: [Data Formats](../53-data-formats-design-checkpoint.md)

## Decision

The XML codec reads UTF-8 XML 1.0 from a buffered stream. Each read returns an
owned start, end, or text event. An empty element has both a start and an end.
A start event carries attributes and the namespace declarations on its tag.
The name of an element or attribute contains the qualified name, local name,
and resolved namespace URI. The default namespace applies to elements.
Text includes character data, character references, and the five predefined
entity references. Newlines follow XML 1.0 normalization rules.

A tree keeps element and text children in source order. Find the first match
for a path of direct-child qualified names relative to an element. A writer
links a tree to ordinary I/O, checks names and namespace bindings, and
escapes text and attribute values. Both reader and writer accept up to 128
nested elements.

Malformed XML, invalid namespace bindings, unsupported declarations, and I/O
failures return a typed error. Read errors hold a zero-based byte offset.
Reject document type declarations and references to any other entity without
resolving them. Comments and processing instructions are skipped. XML 1.1,
external entities, schema validation, XPath, and preservation of the source
spelling are outside this scope.

## Aura Integration

The Rust codec uses `std::io::BufRead` and `std::io::Write` so it can be
exercised without generated code. Publishing `xml.reader(own fs.File)`
requires a reader handle that keeps this codec and its file alive. The
runtime value and native host table belong to the compiler workstream.
The language binding is pending those hooks.

Use an opaque, owned `xml.Reader` runtime value that carries
`xml_codec::XmlReader<BufReader<FileAdapter>>`. Use
`xml_file::read_file` to create it from the existing file resource.
Register owned open, parse, and write calls and a borrowed next call in
`host_builtin_entries!` in `crates/aura-runtime/src/native_runtime.rs`.
The borrowed wrapper receives the reader handle and advances its state
through an exclusive loan. These are the needed names and entry symbols.

| Host Function | Native Entry | Aura Result |
| --- | --- | --- |
| `xml::__aura_reader(own fs.File)` | `aura_host_xml_reader` | `xml.Reader` |
| `xml::__aura_next(mut xml.Reader)` | `aura_host_xml_next` | `Result[xml.Event \| None, xml.Error]` |
| `xml::__aura_parse(str)` | `aura_host_xml_parse` | `Result[xml.Element, xml.Error]` |
| `xml::__aura_dumps(xml.Element)` | `aura_host_xml_dumps` | `Result[str, xml.Error]` |

Publish the matching host metadata and MIR dispatch in the same patch.
Give the handle runtime drop, clone policy, rendering, and type identity
before exposing the module. Add interpreter and native parity fixtures for
the public entry points. Link each wrapper only when a program calls it.
