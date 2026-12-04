# XML Module

Use `xml.reader` to pull events from an open file. Use `xml.parse` when you
want to query a whole document as a tree.

<<< ../../examples/formats/xml_reader.au{aura}

Pass `examples/formats/order.xml` as the example's argument. The example
prints the start names, attribute and namespace counts, and text events.

| API | Signature |
| --- | --- |
| `xml.reader` | `reader(file: own fs.File) -> xml.Reader` |
| `Reader.next` | `next(mut self) -> Result[xml.Event \| None, xml.Error]` |
| `xml.parse` | `parse(text: str) -> Result[xml.Element, xml.Error]` |
| `xml.find` | `find(element: xml.Element, path: list[str]) -> xml.Element \| None` |
| `xml.dumps` | `dumps(element: xml.Element) -> Result[str, xml.Error]` |

The reader owns the file and starts at its current position. It buffers input
in chunks and returns one event at a time. Dropping the reader closes the
file. `next` returns `None` at the end of the document and on reads after
an error.

`Event.Start` holds a name, attributes, and namespace declarations from the
start tag. `Event.End` holds a name. `Event.Text` holds character data and
decoded references. An empty tag produces both a start and an end. A name
has `qualified`, `local`, and `namespace` fields. The default namespace
applies to elements.

`Element.children` keeps element and text nodes in document order. `find`
returns the first matching path of direct-child qualified names. `dumps`
validates names and namespace bindings and escapes text and attributes.

The codec accepts UTF-8 XML 1.0 with up to 128 elements nested. Document
type declarations and non-predefined entity references return errors. The
reader never loads external entities. Errors report their category, a
zero-based byte offset, and a message.
