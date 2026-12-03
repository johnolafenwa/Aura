# ADR-0184: Read And Write CSV Records

- Status: Accepted
- Date: 2026-12-02

## Context

Quoted CSV fields can include delimiters, doubled quotes, and line endings.
A reader that splits physical lines cannot preserve those fields. Reading the
whole file first also caps the size of file that a program can process.

## Decision

`csv.reader(file, dialect)` takes ownership of an `fs.File`. Its `read_row()`
method returns a `Result[list[str] | None, csv.Error]`. Each call reads one
record. `read_header()` consumes one row of distinct names and returns a
`csv.Header` for `read_dict(header)`. `csv.parse(text, dialect)` provides the
same parser for UTF-8 strings.

`csv.stringify(rows, dialect)` writes rows into a string. `csv.write_row(file,
row, dialect)` writes one row to a mutable file. The caller flushes the file
before closing it to observe late I/O errors. Both writers emit CRLF record
terminators and use doubled quotes inside quoted fields.

`csv.Dialect` defaults to a comma and a double quote. The delimiter and quote
are distinct, printable ASCII bytes. The reader accepts either CRLF or LF
between records. A quoted field preserves its bytes, including CR and LF.

`csv.Error` carries a kind and one-based physical line and byte column.
Configuration and writing errors use zero for both coordinates. Syntax
errors point at the unexpected byte or end of input. A UTF-8 error points
at the first invalid sequence, and a header or width error points at the start
of its record. Read failures end a reader because the cursor may have advanced.
`From[io.Error]` preserves the underlying file error when a `try` expression
combines CSV and filesystem calls.

## Scope

The implementation uses Aura source and the existing `fs.File` chunk API. A
stream buffers a fixed chunk and the fields of its current record. CSV adds
no Rust dependency or native runtime symbol. Type inference, cell execution,
and automatic detection of delimiters and headers are outside the API.
