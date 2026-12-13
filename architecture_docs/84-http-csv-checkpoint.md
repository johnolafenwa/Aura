# HTTP Uploads And CSV Throughput

## Upload Framing

Measure seekable files from the logical cursor and restore it before sending.
Send a known length in bounded blocks. Keep generators and unseekable files
chunked. A client setting can require a length or require chunking.
Test each mode against an in-process listener.

## CSV Scanning

Use the native string operations in `csv.parse` to find lines and quotes
and split ordinary records on their delimiter. Keep the reader for quoted
lines. A partial or malformed line retries the original input through the
reader to preserve multiline fields and exact error coordinates. The
reader also handles inputs larger than one record limit and bare carriage
returns. Streaming file reads keep bounded chunks.

A prototype that sliced a byte list for each field made large files slower.
The line scan avoids those slices. Compare native and Python round trips
on the same generated input.

### Round Trip Measurements

On Linux x86-64 the input was 10,000 records, 2,134,890 bytes. Every
twentieth record contained a quoted field with an escaped quote and a
comma. Each run checked that both outputs reproduced the input.

| Median per file | Before | After |
| --- | ---: | ---: |
| Aura | 2689.238 ms | 1279.371 ms |
| Python csv | 145.125 ms | 228.449 ms |

The two runs used the same debug runtime and CLI with release benchmark
code. Each benchmark included its version of the CSV source directly to
hold the compiler constant. The runs shared one CPU on a busy build
machine. These wall times describe that run only. To measure an installed
build, run `python3 benchmarks/csv/compare.py --aura path/to/aura`.
