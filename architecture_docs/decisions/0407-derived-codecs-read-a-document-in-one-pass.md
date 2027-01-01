# ADR-0407: Derived codecs read a document in one pass

Status: Accepted.

## Context

A derived `json.Codec` decoded a class with one generated function per type.
Each took a `json.Value`, looked up each field by name, made a `Result` for
each value, and rebuilt lists an element at a time. Reading a message into
classes took 14 times as long as reading it into plain `json.Value`s.

## Decision

- The compiler writes the shape of the decoded type as text: one line per
  type, naming fields, integer ranges, union members and enum variants.
- `json.__aura_typed_parts(value, shape)` checks the parsed document against
  the shape in one pass over its tape. It returns the integers, floats,
  texts and `json.Value`s of the document in four lists, in the order the
  fields are declared.
- Generated functions take the parts from those lists and build the value.
- A document that does not fit gives no parts. The decoder from before then
  reads it field by field and reports the first error, so every error keeps
  its message and path.
- A type that holds a hand-written codec or a type parameter keeps the
  decoder from before.

The generated functions assume nothing about the lists. Taking a part from
an empty list gives zero, an empty text or `null`, so every generated
function is proved, and none is trusted.

## Consequences

- No source change is needed. Values, defaults and errors do not change.
- A document that fails to decode is read twice.
- A program with a derived codec has more generated functions: about two for
  each class with fields.
- The shape text is a private format between the compiler and its runtime.

## Alternatives

- **Build the objects in the runtime.** The runtime would need each class
  layout and would run field defaults, which are Aura code.
- **Parse the text straight into the parts.** `decode` takes a `json.Value`,
  and errors need the whole document. It would save the tape, about a
  quarter of the remaining time.
