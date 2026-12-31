# Cross-language programs

Thirty-five complete programs, each written in Aura, Python, and Rust, that do the
same work and print the same summary line. They cover the kinds of software
people write: databases, servers, a web browser, compilers and interpreters,
text and data processing, graphics, simulations, and concurrent pipelines.
Timing the three side by side shows where Aura is slow on real code, so the
results can guide performance work.

Each program has its own directory with `<name>.au`, `<name>.py`, and
`<name>.rs`. The Rust versions are bins of the
[Rust baselines](../rust_baselines/README.md) project, behind its
`cross-language` feature. `programs.json` gives each program a small check
size with the line it must print, and a larger bench size.

## Running

```sh
cargo build --release -p aura
npm run check:cross-language   # every version prints the expected line
npm run bench:cross-language   # median wall time of each version, in ms
python3 scripts/bench-cross-language.py --callgrind --repetitions 1 nbody sql_engine
```

To compare both Rust profiles on the same inputs, run

```sh
python3 scripts/bench-cross-language.py --compare-rust --repetitions 9 --raw-json timings.json
```

This mode runs Aura, Rust with overflow checks and release Rust. It checks
the small input first, rotates the order each round and compares every
output. A multiple of three rounds gives each build the same number of
turns in each position. The ratio divides Aura's median wall time by
Rust's for the same program. A value below 1 counts as a win.

The report uses schema 2. It records the first round's order, every sample,
the median of the program ratios and the largest ratio for each Rust
profile. A failed program prevents an aggregate result. The server programs
include scheduling costs. Their results describe the runtimes and workload
in these programs.

The [operation probes](../operation_probes/README.md) measure single
operations, such as a class field read or a `range` loop step, in Aura and
Rust, for work aimed at one cost.

`npm run ci` runs the check, which records no times. The timed mode builds
the Rust versions with the `cross-language` profile, which is the release
profile with overflow checks on, builds the Aura versions with `aura build`,
and runs the Python versions with the `python3` that runs the script. Each
version runs three times at the bench size and the median counts. The three
versions must print the same line. `--callgrind` also counts the instructions
the Aura and Rust versions execute under valgrind, and `--raw-json` saves
every sample with the commit.

## Build times

A program with `"build_times": true` in `programs.json` is also a subject of
the build-time check:

```sh
cargo build --release -p aura -p aura-runtime
npm run check:build-times
python3 scripts/bench-compile-time.py --check --repetitions 3 sql_engine
```

The check times a first build and a build after an edit, with `aura build`
and with `aura build --dev`. Each edit adds a line that prints to `main`, and
the edited program must print that line and the expected one. The check fails
when an edit compiles more than four units with `--dev`, or when that rebuild
takes longer than 2 s, a limit for shared CI machines. `--raw-json` saves
every sample.

## Programs

| Program | What it does |
| --- | --- |
| `astar_pathfinding` | Game AI: A* path finding on a weighted grid with a binary heap |
| `bank_ledger` | Business logic: accounts with typed errors and a double-entry journal |
| `binary_trees` | Allocation: builds and walks many complete binary trees (Benchmarks Game) |
| `bytecode_vm` | A two-pass assembler and a stack-machine dispatch loop running three programs |
| `csv_aggregate` | Parses a CSV sales export and aggregates it by region, product, and month |
| `date_time` | The `time` module over generated instants: RFC 3339 text out and back, Duration arithmetic, calendar fields, and a log layout out and back |
| `docdb` | A schemaless JSON document database with a primary and a secondary index, saved and reloaded as JSON lines |
| `file_io` | Writes and reads a line log, a binary record file, and a directory of small files |
| `graph_paths` | BFS, Dijkstra with a binary heap, and union-find on a random graph |
| `gunzip` | Decompresses gzip data. The Aura version is the [proved decoder](../../examples/packages/inflate) written in Aura, Rust uses `zlib-rs`, and Python its built-in zlib |
| `hashing` | FNV-1a, CRC-32, Adler-32, and content-defined chunking over a byte buffer |
| `http_api` | An HTTP JSON item service and a client, over loopback |
| `http_stream` | An HTTP client reading a chunked body in line batches, server-sent events one at a time, and small replies, all over one kept connection |
| `image_filters` | Blur, edge detection, a histogram, downscaling, and PGM encoding |
| `interpreter` | Lexes, parses, and runs a small imperative language with a tree-walking interpreter |
| `json_roundtrip` | Parses, walks, and serializes an API-style JSON payload |
| `kv_server` | A key-value server with a line protocol over loopback TCP |
| `lru_cache` | A least-recently-used cache with string keys |
| `lzw_compress` | LZW with 12-bit codes and run-length coding, both round-tripped |
| `markdown_render` | Renders Markdown with headings, lists, code blocks, quotes, and inline markup to HTML |
| `mini_browser` | A text-mode web browser: fetches pages over HTTP, parses HTML and CSS, lays out text, follows links |
| `nbody` | The n-body simulation of the Jovian planets (Benchmarks Game) |
| `order_book` | A limit order book with price-time priority matching |
| `payments_ledger` | Payments between accounts with overdraft limits. The Aura version proves that no payment creates or loses money or takes an account below its limit |
| `pubsub_broker` | A publish/subscribe broker with topic fan-out and mailboxes, over loopback TCP |
| `raytracer` | A ray tracer with shadows and reflections |
| `regex_match` | A regular-expression compiler and Pike VM run over generated log lines |
| `regex_scan` | The `regex` module over generated log lines: a test, groups, every match with its position, a rewrite, and a split |
| `sort_records` | Built-in sorts, key sorts, string sorts, and hand-written quicksort and merge sort |
| `spreadsheet` | Formulas, a dependency graph in topological order, and recalculation after edits |
| `sql_engine` | A SQL tokenizer, parser, planner, and executor with an id index, range scans, updates, deletes, and `GROUP BY` |
| `stream_io` | Reads a log in line batches and in 64 KiB chunks, with gzip and HMAC-SHA256 on each chunk |
| `task_pool` | A worker pool on bounded queues, a three-stage pipeline, and a fan-out of tasks |
| `template_render` | A Mustache-style template engine producing HTML pages |
| `text_diff` | A line diff with the Myers O(ND) algorithm, checked against an LCS table |
| `word_freq` | Tokenizes a generated corpus and counts words and bigrams |

## Rules

- Every program makes its own input from a seeded MINSTD generator,
  `state * 48271 % 2147483647`, so all three versions see the same data and no
  data files are needed. `file_io`, `stream_io`, and `docdb` also take a work
  directory, which the script creates fresh for each run.
- The three versions use the same algorithms and data layout, written the way
  each language is usually written. Each uses its own standard library for
  collections, strings, JSON, files, and sockets. `gunzip` is the exception:
  it compares three decoders of the same format.
- Integers are 64-bit, and the Rust versions keep overflow checks on, as Aura
  checks every integer operation.
- The concurrent programs use asyncio in Python, tokio's multi-thread runtime
  in Rust, and tasks and queues in Aura. The network programs talk over
  loopback TCP and serve one connection at a time.
- Each program prints one line, `<name> key=value ...`, and the versions must
  match it exactly. Floating-point results are printed with fixed digits.
- Where Aura lacks a feature, the Aura version works around it and a comment
  says why.

## Recorded results

Measured on 30 December 2026 at the 0.19.0 release candidate, in a Linux
x86-64 container with 4 vCPUs, Python 3.13.18, and Rust 1.95.0. Each time
is the median of ten whole-process runs at the bench size (twenty for
Python and Rust), pooled from two passes, so it includes process startup
and, for Aura, the runtime's task scheduler. Lower ratios are better for
Aura. The Aura 0.18.0 column is the same program built by the published
0.18.0 release archive, measured in the same passes on the same machine.
This machine is faster than the one 0.18.0 was measured on, so compare the
two columns here and not these times with earlier releases. The Aura
0.19.0 programs are built with the bundled solver, which removes the checks
it proves. `csv_aggregate`, `graph_paths` and `interpreter` gained one line
each since 0.18.0. `file_io` syncs a file to disk in all three versions.

| Program | Size | Python ms | Rust ms | Aura ms | Aura 0.18.0 ms | Aura / Python | Aura / Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `astar_pathfinding` | 500 | 1,655 | 67 | 69 | 75 | 0.04x | 1.0x |
| `bank_ledger` | 200000 | 253 | 21 | 27 | 31 | 0.11x | 1.3x |
| `binary_trees` | 14 | 233 | 45 | 70 | 96 | 0.30x | 1.5x |
| `bytecode_vm` | 200000 | 1,694 | 29 | 26 | 27 | 0.02x | 0.9x |
| `csv_aggregate` | 200000 | 337 | 86 | 122 | 125 | 0.36x | 1.4x |
| `date_time` | 200000 | 3,785 | 153 | 140 | 232 | 0.04x | 0.9x |
| `docdb` | 50000 | 411 | 234 | 191 | 195 | 0.46x | 0.8x |
| `file_io` | 300000 | 356 | 74 | 90 | 146 | 0.25x | 1.2x |
| `graph_paths` | 200000 | 3,617 | 160 | 287 | 247 | 0.08x | 1.8x |
| `hashing` | 2000000 | 1,078 | 34 | 31 | 41 | 0.03x | 0.9x |
| `http_api` | 3000 | 696 | 246 | 108 | 98 | 0.16x | 0.4x |
| `http_stream` | 400000 | 4,249 | 424 | 264 | 229 | 0.06x | 0.6x |
| `image_filters` | 1000 | 1,946 | 35 | 33 | 38 | 0.02x | 0.9x |
| `interpreter` | 20000 | 2,364 | 227 | 246 | 335 | 0.10x | 1.1x |
| `json_roundtrip` | 50 | 334 | 94 | 127 | 177 | 0.38x | 1.4x |
| `kv_server` | 50000 | 1,825 | 1,611 | 236 | 232 | 0.13x | 0.1x |
| `lru_cache` | 200000 | 175 | 19 | 33 | 37 | 0.19x | 1.8x |
| `lzw_compress` | 1000000 | 355 | 30 | 50 | 56 | 0.14x | 1.7x |
| `markdown_render` | 20000 | 602 | 44 | 48 | 58 | 0.08x | 1.1x |
| `mini_browser` | 500 | 633 | 131 | 165 | 187 | 0.26x | 1.3x |
| `nbody` | 300000 | 1,254 | 12 | 17 | 17 | 0.01x | 1.4x |
| `order_book` | 100000 | 109 | 5 | 7 | 7 | 0.07x | 1.6x |
| `pubsub_broker` | 50000 | 2,128 | 1,705 | 333 | 329 | 0.16x | 0.2x |
| `raytracer` | 500 | 2,112 | 20 | 21 | 21 | 0.01x | 1.1x |
| `regex_match` | 5000 | 1,213 | 65 | 54 | 93 | 0.04x | 0.8x |
| `regex_scan` | 200000 | 1,416 | 229 | 504 | 531 | 0.36x | 2.2x |
| `sort_records` | 100000 | 671 | 60 | 81 | 79 | 0.12x | 1.4x |
| `spreadsheet` | 1200 | 617 | 23 | 66 | 63 | 0.11x | 2.8x |
| `sql_engine` | 10000 | 464 | 31 | 100 | 111 | 0.22x | 3.2x |
| `stream_io` | 400000 | 669 | 284 | 277 | 298 | 0.41x | 1.0x |
| `task_pool` | 100000 | 572 | 133 | 130 | 133 | 0.23x | 1.0x |
| `template_render` | 10000 | 465 | 178 | 236 | 258 | 0.51x | 1.3x |
| `text_diff` | 20000 | 1,226 | 47 | 54 | 61 | 0.04x | 1.2x |
| `word_freq` | 500000 | 466 | 116 | 179 | 204 | 0.39x | 1.5x |

All 34 Aura programs take 4.4 seconds, against 40.0 seconds for Python and
6.7 seconds for Rust. The median program takes 0.13 times Python's time and
1.19 times Rust's. Every program is faster than Python, `file_io` included.

`payments_ledger` came after this run and is not in the table or the totals. On
another machine its 50,000 payments took 76 ms in Python, 3 ms in Rust and
3,495 ms in Aura. `aura build` proves every contract of the ledger and drops
the stop for a failed check, but the program still computes the conditions,
and several of them read all 1,000 balances on each payment.
Twelve take less time than Rust. The highest ratio is `sql_engine` at 3.2x.

With 0.18.0 the same programs take 4.9 seconds in the same passes, and
their median is 1.43 times Rust's time. The difference is speed rounds 28
to 47 and the checks that a build now proves and removes.

- `http_api` takes 11% longer than with 0.18.0 and `http_stream` 15%
  longer, and both run 9% more instructions. The HTTP client and listener
  gained HTTP/2 in this release. The extra work is spread over many
  functions, and its cause was not pinned down. Both still take about half
  of Rust's time.
- `graph_paths` reads 16% longer but runs 13% fewer instructions. Its
  medians moved between 256 and 299 ms from one pass to the next.

`gunzip` came after this run and is not in the table or the totals. On 30
December 2026, on another machine, it took 311 ms in Python, 209 ms in Rust
and 259 ms in Aura at size 50000, the median of ten runs. Its Aura version runs
1,577.3 million instructions and Rust's 1,801.5 million. Python and Rust call
a decoder written for speed, and Aura runs one written in Aura.

### Instruction counts

Instructions executed under callgrind at the bench size, in millions, one
run each, measured on 30 December 2026 for the 0.19.0 release candidate
against the published 0.18.0 archive. They vary much less from run to run
than times do. The threaded programs (`http_api`, `kv_server`,
`pubsub_broker`, `task_pool`) and `file_io` still move by up to a
percent.

| Program | Rust M | Aura M | Aura 0.18.0 M | Change | Aura / Rust |
| --- | ---: | ---: | ---: | ---: | ---: |
| `astar_pathfinding` | 300.4 | 329.0 | 405.1 | -18.8% | 1.1x |
| `bank_ledger` | 316.0 | 357.4 | 444.1 | -19.5% | 1.1x |
| `binary_trees` | 778.1 | 874.6 | 1,422.8 | -38.5% | 1.1x |
| `bytecode_vm` | 457.1 | 521.5 | 561.0 | -7.0% | 1.1x |
| `csv_aggregate` | 1,329.8 | 1,557.1 | 1,775.5 | -12.3% | 1.2x |
| `date_time` | 1,998.2 | 2,150.9 | 3,450.8 | -37.7% | 1.1x |
| `docdb` | 1,365.1 | 1,606.2 | 2,013.9 | -20.2% | 1.2x |
| `file_io` | 536.7 | 524.6 | 795.4 | -34.0% | 1.0x |
| `graph_paths` | 557.5 | 674.2 | 774.2 | -12.9% | 1.2x |
| `hashing` | 182.6 | 153.6 | 223.9 | -31.4% | 0.8x |
| `http_api` | 168.3 | 407.4 | 373.1 | +9.2% | 2.4x |
| `http_stream` | 1,333.6 | 2,727.4 | 2,503.8 | +8.9% | 2.0x |
| `image_filters` | 297.1 | 332.5 | 433.8 | -23.4% | 1.1x |
| `interpreter` | 4,476.6 | 5,112.1 | 6,535.3 | -21.8% | 1.1x |
| `json_roundtrip` | 1,285.2 | 1,698.3 | 2,151.8 | -21.1% | 1.3x |
| `kv_server` | 379.1 | 756.1 | 745.7 | +1.4% | 2.0x |
| `lru_cache` | 238.4 | 397.1 | 448.9 | -11.5% | 1.7x |
| `lzw_compress` | 273.2 | 543.6 | 640.5 | -15.1% | 2.0x |
| `markdown_render` | 320.9 | 376.0 | 450.7 | -16.6% | 1.2x |
| `mini_browser` | 729.2 | 1,473.7 | 1,803.4 | -18.3% | 2.0x |
| `nbody` | 120.1 | 210.9 | 234.3 | -10.0% | 1.8x |
| `order_book` | 19.8 | 43.4 | 47.9 | -9.5% | 2.2x |
| `pubsub_broker` | 846.9 | 1,355.4 | 1,405.3 | -3.6% | 1.6x |
| `raytracer` | 174.5 | 243.4 | 245.1 | -0.7% | 1.4x |
| `regex_match` | 1,200.7 | 1,050.4 | 1,778.3 | -40.9% | 0.9x |
| `regex_scan` | 3,492.0 | 6,234.8 | 6,555.0 | -4.9% | 1.8x |
| `sort_records` | 468.0 | 496.5 | 557.1 | -10.9% | 1.1x |
| `spreadsheet` | 179.2 | 287.1 | 316.5 | -9.3% | 1.6x |
| `sql_engine` | 437.4 | 842.8 | 971.0 | -13.2% | 1.9x |
| `stream_io` | 3,444.1 | 3,108.8 | 3,238.3 | -4.0% | 0.9x |
| `task_pool` | 532.0 | 944.0 | 1,066.7 | -11.5% | 1.8x |
| `template_render` | 3,204.9 | 3,518.3 | 3,966.7 | -11.3% | 1.1x |
| `text_diff` | 497.7 | 519.8 | 631.8 | -17.7% | 1.0x |
| `word_freq` | 1,105.8 | 1,733.5 | 1,976.3 | -12.3% | 1.6x |

The 34 programs run 43,162 million instructions, against 50,944 million
with 0.18.0 and 33,046 million for Rust. The median program runs 1.19 times
Rust's instructions, against 1.57 with 0.18.0. 20 programs run fewer than
1.5 times Rust's instructions, and four run more than twice: `http_api`
(2.4x), `order_book` (2.2x), `http_stream` (2.0x) and `mini_browser` (2.0x).

- 31 programs run fewer instructions. `regex_match` runs 41% fewer,
  `binary_trees` 39% fewer and `date_time` 38% fewer.
- `http_api` and `http_stream` run 9% more, and `kv_server` 1.4% more.
- `file_io`, `hashing`, `regex_match` and `stream_io` run fewer instructions
  than Rust.
