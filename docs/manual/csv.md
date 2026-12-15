# CSV Module

The `csv` module reads and writes comma-separated values. Quoted fields can
contain commas, quotes, and newlines. Use `csv.reader` and `csv.write_row` to
process a file one record at a time.

<<< ../../examples/csv/contacts.au{aura}

The example creates `contacts.csv` in its working directory and prints one
contact. `read_header()` consumes the first record as column names.
`read_dict(header)` pairs the names with the fields in each later record.
Use `read_row()` for a file without a header.

## Public API

| API | Signature or fields |
| --- | --- |
| `csv.Dialect` | `delimiter: uint8 = 44`, `quote: uint8 = 34` |
| `csv.reader` | `reader(file: own fs.File, dialect: csv.Dialect \| None = None) -> Result[csv.Reader, csv.Error]` |
| `Reader.read_row` | `read_row(mut self) -> Result[list[str] \| None, csv.Error]` |
| `Reader.read_header` | `read_header(mut self) -> Result[csv.Header, csv.Error]` |
| `Reader.read_dict` | `read_dict(mut self, header: csv.Header) -> Result[dict[str, str] \| None, csv.Error]` |
| `csv.max_record_bytes` | `max_record_bytes() -> int64` |
| `csv.parse` | `parse(text: str, dialect: csv.Dialect \| None = None) -> Result[list[list[str]], csv.Error]` |
| `csv.stringify` | `stringify(rows: list[list[str]], dialect: csv.Dialect \| None = None) -> Result[str, csv.Error]` |
| `csv.write_row` | `write_row(file: mut fs.File, row: list[str], dialect: csv.Dialect \| None = None) -> Result[None, csv.Error]` |
| `csv.Error` | `kind: csv.ErrorKind`, `line: int64`, `column: int64` |

`reader` owns the file and starts at its current position. The reader keeps
a chunk and the current record in memory. Dropping it closes the file.
`read_row` and `read_dict` return `None` at end of file. After a read error,
the reader returns `None` on later reads.

`write_row` uses the file's write buffer. Call `file.flush()` before closing
it so a late write error reaches the program.

## Delimiters And Quoting

The default dialect uses a comma and a double quote. To read semicolons
with single quotes, pass `csv.Dialect(delimiter=59, quote=39)`. Both bytes
must be printable ASCII and they must differ.

The reader accepts CRLF or LF record endings and a final record without an
ending. A quote must start a field. Inside a quoted field, a doubled quote
represents one quote. Delimiters, CR, and LF inside a quoted field are kept
as data. The writer adds CRLF after each record and quotes fields that contain
a delimiter, quote, CR, or LF.

An empty input has no records. A blank line is a record with one empty
field. A delimiter with nothing after it represents a final empty field.
Plain rows can have different field counts. Header-based reads require a
field for every name.

## Record Limit

`csv.max_record_bytes()` returns 67,108,864. The reader and writer
enforce this limit in bytes. `stringify` applies it to the entire output,
including delimiters, quotes and line endings.

## Errors

`csv.Error.line` and `column` count physical lines and UTF-8 byte columns from
one. A syntax error points to the unexpected byte or end of input. Error
coordinates are zero when the operation has no input position.

| Kind | Cause |
| --- | --- |
| `InvalidDialect` | The delimiter and quote are equal or either is outside printable ASCII. |
| `Syntax(message)` | Quoting or a record ending is malformed. |
| `InvalidUtf8` | A field contains invalid UTF-8. The coordinates mark the first invalid sequence. |
| `MissingHeader` | The file ends before the next header record. |
| `DuplicateHeader(name)` | A header name occurs twice. The coordinates mark the record's start. |
| `WrongWidth(expected, actual)` | The record has a different field count from the header. The coordinates mark the record's start. |
| `EmptyRecord` | A writer receives a list with zero fields. |
| `TooLarge` | A record or the result of `stringify` exceeds 64 MiB. |
| `Io(error)` | The underlying file operation returns an `io.Error`. A `try` expression can also convert a filesystem error to this kind. |

[Design record](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0184-streaming-csv-records.md)

## Measuring Throughput

From the repository root, run `python3 benchmarks/csv/compare.py`.
Use `--aura path/to/aura` to select the compiler and `--rows 10000`
to set the number of records.

The script generates one file in a temporary directory. It runs
`aura bench` and Python's `csv` module on that file. Each iteration
reads the input, parses all records and writes the result. The script
checks both outputs against the input and prints the median times.
Keep the file within the [CSV limits](#errors).
