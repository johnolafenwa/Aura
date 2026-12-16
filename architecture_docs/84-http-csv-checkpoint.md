# HTTP Uploads And CSV Throughput

## Upload Framing

Measure seekable files from the logical cursor and restore it before sending.
Send a known length in bounded blocks. Keep generators and unseekable files
chunked. A client setting can require a length or require chunking.
Test each mode against an in-process listener.

## CSV Scanning

Split unquoted lines on the delimiter. For a quoted line, split on the
quote first. Split only the spans outside quotes on the delimiter. Join
pieces separated by a doubled quote with one literal quote. Both scans
use native string operations.

Retry the whole input with the byte reader if a line has unmatched quotes
or an invalid field boundary. This preserves multiline fields and physical
error coordinates. Bare carriage returns and inputs over 64 MiB also use
the reader. Streaming reads keep bounded chunks.

### Round Trip Measurements

On Linux x86-64, Aura took 46% less time per file with bulk scanning.
Python's `csv` module remained faster. Each run read, parsed, encoded and
wrote 10,000 rows totaling 2,134,890 bytes. Every twentieth row contained
a comma and an escaped quote in one field. Both outputs matched the input
byte for byte.

| Median per file | Byte reader | Bulk scan |
| --- | ---: | ---: |
| Aura | 418.657 ms | 226.588 ms |
| Python csv in the same run | 54.474 ms | 45.718 ms |

The baseline used `csv.au` from `01d30d73`. Both runs used the same
debug CLI and runtime, with release benchmark code. Each benchmark
included its version of the CSV source directly to hold the compiler
constant. The table shows the median of 15 samples. Machine load varies
between runs. To measure an installed build, run
`python3 benchmarks/csv/compare.py --aura path/to/aura`.

## Data Format Contracts

Expose facts about format calls only where the runtime guarantees them.
Check each host fact at the forwarding boundary. Prove Aura methods against
their bodies. Test callers with the same fact and exercise the opposite
clause in a trusted caller to check the trap. Keep parser and writer loops
free of per-byte checks.

### Boundary Choices

- CSV has no host functions. Its raw namespace is empty. The public
  `max_record_bytes()` function exposes the same limit the reader and
  writer enforce. Read it once before the field loop and once before the
  row loop. Keep the parser's byte step free of extra calls.
- HTTP caps the pool at 64 entries under its lock. `Response.ok()` reports
  exactly the interval 200 through 299. Do not assume a wider 100 through
  599 range for arbitrary response values.
- The regex engine counts non-overlapping matches and emits two offsets
  per match. Splitting always emits a final piece. The host declarations
  are private. The caller tests load these declarations with trusted stub
  bodies. A separate runtime test calls the real search.
- An empty TOML document parses to an empty table.

### Contracts That Need Compiler Support

The existing contract loader requires a matching host signature and a
nonempty set of declarations. No empty files or synthetic preconditions
stand in for the following cases.

- CSV has no host signature to register.
- JSON needs the host wrapper to preserve the clause's type information.
  `json.into_array(value: own json.Value) -> list[json.Value] | None`
  with `ensures result is None or len(result) < 9223372036854775807`
  raised AU4001 for an empty array. The wrapper called `len` on the
  union instead of the list. The same clause on an ordinary trusted
  function runs. The direct runtime calls for `is_valid`, `dumps` and
  `is_null` must stay direct to preserve MIR lowering and element loans.
- All YAML calls return `Result`. The checker rejects both a match in a
  clause and `result.is_ok()` with AU2048. Permit and model the pure
  predicate `Result[T, E].is_ok(self) -> bool` in contracts. For example,
  `yaml.dump_all(values)` can promise `len(values) > 0 or result.is_ok()`.
  An empty list reaches the encoder's finish step with no document writes.
- Checking `def __aura_find(element: xml.Element, path: list[str]) -> xml.Element | None`
  reports AU2001, unknown type `xml.Element`. Call the existing
  `xml_source_imports(name, imports, &mut registry)` in
  `host_contracts::check` before checking these declarations. An empty
  path returns the root. A path of 128 or more names returns `None`.
  The public `xml.find` in the separately maintained source module also
  needs these clauses.
- To pass regex facts to user code, mirror the host clauses on
  `Regex.count`, `Regex.split` and `Regex.matches` in `std/regex.au`.
  The matches method unpacks pairs, so it needs its own relation to the
  number of pairs, not the parity clause for the packed list.

### Verifier Reproductions

An imported JSON variant in a postcondition does not reach a caller.
The following yields AU5101 at `absent`. Replacing the import with a
local enum with variants `Null` and `Other(bool)` proves the same claim.
A trial host clause on `json.as_bool` naming `json.Value.Null` also
made a user file named `json.au` fail with AU4001. A program that only
printed 42 assigned an untyped local in the wrapper while looking up
the variant in the user module. Lower host clauses in their declaring
namespace before adding a clause that refers to a variant.

```text
from json import Value

@trusted("only Bool has a boolean")
def read(value: Value) -> bool | None:
    ensures value != Value.Null or result is None
    todo

def absent() -> bool | None:
    ensures result is None
    return read(Value.Null)
```

The CSV reader used nested patterns of the form
`case Result.Ok(list[str] as row)`. The ownership assertion the compiler
inserts for the selected payload reported AU5101 for `Reader.read_row`
and AU5104 for `Reader.read_byte`. Bind the whole success payload first.
This keeps the ownership transfer and avoids an assertion about a second
read of the same payload. The reader still marks end of input and errors
as final.

```text
def consume(row: own Result[list[str] | None, str]):
    match own row:
        case Result.Ok(list[str] as values):
            print(values)
        case _:
            pass
```

### Cost

Run `aura bench --json benchmarks/format_contracts/operations.au` with
the baseline and candidate compilers and the same runtime archive. Three
alternating Linux x86-64 runs gave these medians of the reported medians.
The baseline was 2b0e8c7. The candidate included the contracts and the
writer loop changes. Neither benchmark calls the CSV reader.

| Work per invocation | Baseline | With contracts |
| --- | ---: | ---: |
| Compile a pattern and count matches 100 times | 269.6 µs | 376.8 µs |
| Write one six-field CSV row | 165.1 µs | 104.3 µs |

These are shared-machine measurements. The three regex medians ranged
from 136.7 to 337.4 µs before and 96.9 to 381.8 µs after. The spread
precludes a speed claim. There is one check after each search and none
per candidate match or CSV byte. The writer reads the limit before
iterating over fields. Do not add wrappers around the byte reader or a
predicate on each field.
