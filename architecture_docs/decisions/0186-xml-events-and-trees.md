# ADR-0186: Read XML As Events And Write Trees

- Status: Accepted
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

The Rust codec uses `std::io::BufRead` and `std::io::Write`. The public
`xml.Reader` owns a private managed handle carrying
`xml_codec::XmlReader<BufReader<FileAdapter>>`. The handle's destructor
releases the parser and its file. `Reader.next(mut self)` advances under an
exclusive Aura loan. The native entry consumes an ABI transport reference
to the managed handle.

| Host Function | Native Entry | Aura Result |
| --- | --- | --- |
| `xml::__aura_reader(own fs.File)` | `aura_host_xml_reader` | Private reader handle |
| `xml::__aura_next` | `aura_host_xml_next` | `Result[xml.Event \| None, xml.Error]` |
| `xml::__aura_parse(str)` | `aura_host_xml_parse` | `Result[xml.Element, xml.Error]` |
| `xml::__aura_dumps(xml.Element)` | `aura_host_xml_dumps` | `Result[str, xml.Error]` |
| `xml::__aura_find(xml.Element, list[str])` | `aura_host_xml_find` | `xml.Element \| None` |

The interpreter uses the same host adapters. Example coverage exercises
streaming, tree lookup, escaping, and the document type error on the
interpreter and LLVM backend. Each wrapper links when a program calls it.
