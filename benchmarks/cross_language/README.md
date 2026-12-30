# Cross-language programs

Thirty-four complete programs, each written in Aura, Python, and Rust, that do the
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
  collections, strings, JSON, files, and sockets.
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

Measured on 29 November 2026 at the 0.18.0 release candidate, in a Linux
x86-64 container with 4 vCPUs (Intel Xeon, 2.1 GHz), Python 3.13.18, and
Rust 1.97.0. Each time is the median of twenty whole-process runs at the
bench size, pooled from four passes, so it includes process startup and,
for Aura, the runtime's task scheduler. Lower ratios are better for Aura.
The Aura 0.17.0 column is the same program built by the published 0.17.0
release archive, measured in the same passes on the same machine. The
program sources are the ones 0.17.0 was measured with. `file_io` syncs a
file to disk in all three versions, and its Aura medians ran from 1,682
to 2,313 ms between passes.

| Program | Size | Python ms | Rust ms | Aura ms | Aura 0.17.0 ms | Aura / Python | Aura / Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `astar_pathfinding` | 500 | 2,171 | 92 | 117 | 151 | 0.05x | 1.3x |
| `bank_ledger` | 200000 | 324 | 32 | 62 | 142 | 0.19x | 1.9x |
| `binary_trees` | 14 | 325 | 60 | 149 | 176 | 0.46x | 2.5x |
| `bytecode_vm` | 200000 | 2,079 | 37 | 35 | 60 | 0.02x | 0.9x |
| `csv_aggregate` | 200000 | 506 | 131 | 193 | 504 | 0.38x | 1.5x |
| `date_time` | 200000 | 5,070 | 220 | 314 | 405 | 0.06x | 1.4x |
| `docdb` | 50000 | 641 | 510 | 425 | 400 | 0.66x | 0.8x |
| `file_io` | 300000 | 999 | 948 | 1,752 | 2,163 | 1.75x | 1.8x |
| `graph_paths` | 200000 | 5,901 | 324 | 488 | 1,048 | 0.08x | 1.5x |
| `hashing` | 2000000 | 1,524 | 45 | 57 | 66 | 0.04x | 1.3x |
| `http_api` | 3000 | 1,026 | 379 | 152 | 183 | 0.15x | 0.4x |
| `http_stream` | 400000 | 5,662 | 724 | 332 | 1,007 | 0.06x | 0.5x |
| `image_filters` | 1000 | 2,772 | 55 | 63 | 79 | 0.02x | 1.1x |
| `interpreter` | 20000 | 2,816 | 325 | 466 | 932 | 0.17x | 1.4x |
| `json_roundtrip` | 50 | 456 | 157 | 267 | 293 | 0.59x | 1.7x |
| `kv_server` | 50000 | 2,682 | 2,331 | 374 | 489 | 0.14x | 0.2x |
| `lru_cache` | 200000 | 214 | 27 | 57 | 91 | 0.27x | 2.2x |
| `lzw_compress` | 1000000 | 452 | 42 | 79 | 224 | 0.17x | 1.9x |
| `markdown_render` | 20000 | 815 | 61 | 82 | 269 | 0.10x | 1.3x |
| `mini_browser` | 500 | 867 | 216 | 317 | 750 | 0.37x | 1.5x |
| `nbody` | 300000 | 1,288 | 16 | 24 | 32 | 0.02x | 1.5x |
| `order_book` | 100000 | 140 | 7 | 11 | 22 | 0.08x | 1.6x |
| `pubsub_broker` | 50000 | 3,118 | 2,502 | 609 | 847 | 0.20x | 0.2x |
| `raytracer` | 500 | 2,670 | 26 | 31 | 98 | 0.01x | 1.2x |
| `regex_match` | 5000 | 1,570 | 93 | 146 | 472 | 0.09x | 1.6x |
| `regex_scan` | 200000 | 1,830 | 331 | 803 | 1,062 | 0.44x | 2.4x |
| `sort_records` | 100000 | 1,164 | 103 | 158 | 390 | 0.14x | 1.5x |
| `spreadsheet` | 1200 | 918 | 34 | 124 | 164 | 0.14x | 3.7x |
| `sql_engine` | 10000 | 595 | 49 | 213 | 333 | 0.36x | 4.4x |
| `stream_io` | 400000 | 927 | 407 | 469 | 721 | 0.51x | 1.2x |
| `task_pool` | 100000 | 737 | 261 | 294 | 362 | 0.40x | 1.1x |
| `template_render` | 10000 | 575 | 261 | 385 | 855 | 0.67x | 1.5x |
| `text_diff` | 20000 | 1,740 | 84 | 116 | 148 | 0.07x | 1.4x |
| `word_freq` | 500000 | 736 | 236 | 413 | 588 | 0.56x | 1.7x |

All 34 Aura programs take 9.6 seconds, against 55.3 seconds for Python
and 11.1 seconds for Rust. The median program takes 0.16 times Python's
time and 1.47 times Rust's. Aura is faster than Python on 33 programs and
slower on `file_io`, which waits on the disk. No program is above 8x
Rust; the highest is `sql_engine` at 4.4x. Six programs take less time
than Rust: the four threaded network and task programs (`http_api`,
`http_stream`, `kv_server`, `pubsub_broker`), `docdb` and `bytecode_vm`.

With 0.17.0 the same programs take 15.5 seconds in the same passes, and
their median is 2.68 times Rust's time and 0.33 times Python's. The
difference is the work of the speed rounds since 0.17.0: `str` values and
`Result` values travel as machine words, list and dictionary operations
work in place, list elements and fields are lent instead of copied, and
slow paths are kept out of hot loops. `template_render` takes 385 ms
against 855 and is now faster than Python's 575.

### Instruction counts

Instructions executed under callgrind at the bench size, in millions, one
run each, measured on 29 November 2026 for the 0.18.0 release candidate
against the published 0.17.0 archive. They vary much less from run to run
than times do. The threaded programs (`http_api`, `kv_server`,
`pubsub_broker`, `task_pool`) and `file_io` still move by up to a
percent.

| Program | Rust M | Aura M | Aura 0.17.0 M | Change | Aura / Rust |
| --- | ---: | ---: | ---: | ---: | ---: |
| `astar_pathfinding` | 300.4 | 405.1 | 901.7 | -55.1% | 1.3x |
| `bank_ledger` | 315.9 | 444.1 | 1,334.5 | -66.7% | 1.4x |
| `binary_trees` | 778.1 | 1,422.8 | 1,786.1 | -20.3% | 1.8x |
| `bytecode_vm` | 457.1 | 561.0 | 868.1 | -35.4% | 1.2x |
| `csv_aggregate` | 1,329.8 | 1,775.5 | 4,079.0 | -56.5% | 1.3x |
| `date_time` | 1,998.2 | 3,450.8 | 4,226.4 | -18.3% | 1.7x |
| `docdb` | 1,365.4 | 2,013.9 | 1,981.2 | +1.7% | 1.5x |
| `file_io` | 536.7 | 787.2 | 2,850.0 | -72.4% | 1.5x |
| `graph_paths` | 557.5 | 774.2 | 3,059.9 | -74.7% | 1.4x |
| `hashing` | 182.6 | 223.9 | 271.4 | -17.5% | 1.2x |
| `http_api` | 177.3 | 373.1 | 549.9 | -32.1% | 2.1x |
| `http_stream` | 1,336.4 | 2,504.1 | 8,830.4 | -71.6% | 1.9x |
| `image_filters` | 297.1 | 433.8 | 753.9 | -42.5% | 1.5x |
| `interpreter` | 4,476.6 | 6,535.3 | 13,180.7 | -50.4% | 1.5x |
| `json_roundtrip` | 1,459.0 | 2,151.6 | 2,400.6 | -10.4% | 1.5x |
| `kv_server` | 379.8 | 755.0 | 1,672.4 | -54.9% | 2.0x |
| `lru_cache` | 239.5 | 450.8 | 792.2 | -43.1% | 1.9x |
| `lzw_compress` | 273.2 | 640.5 | 1,946.6 | -67.1% | 2.3x |
| `markdown_render` | 320.9 | 450.7 | 2,275.8 | -80.2% | 1.4x |
| `mini_browser` | 727.4 | 1,803.4 | 4,521.7 | -60.1% | 2.5x |
| `nbody` | 120.1 | 234.3 | 447.0 | -47.6% | 2.0x |
| `order_book` | 19.8 | 47.9 | 156.0 | -69.3% | 2.4x |
| `pubsub_broker` | 847.2 | 1,405.3 | 3,768.1 | -62.7% | 1.7x |
| `raytracer` | 174.5 | 245.1 | 871.1 | -71.9% | 1.4x |
| `regex_match` | 1,200.8 | 1,778.3 | 4,954.1 | -64.1% | 1.5x |
| `regex_scan` | 3,492.0 | 6,555.0 | 9,198.1 | -28.7% | 1.9x |
| `sort_records` | 468.0 | 557.1 | 2,294.0 | -75.7% | 1.2x |
| `spreadsheet` | 179.2 | 316.5 | 617.9 | -48.8% | 1.8x |
| `sql_engine` | 437.3 | 971.0 | 2,100.5 | -53.8% | 2.2x |
| `stream_io` | 3,444.2 | 3,237.7 | 5,937.1 | -45.5% | 0.9x |
| `task_pool` | 530.4 | 1,066.7 | 1,829.8 | -41.7% | 2.0x |
| `template_render` | 3,172.1 | 3,966.7 | 8,374.2 | -52.6% | 1.3x |
| `text_diff` | 497.7 | 631.8 | 1,123.7 | -43.8% | 1.3x |
| `word_freq` | 1,105.8 | 1,976.2 | 3,434.5 | -42.5% | 1.8x |

The 34 programs run 50,947 million instructions, against 103,388
million with 0.17.0 and 33,198 million for Rust. The median program runs
1.48 times Rust's instructions, against 3.38 with 0.17.0. 18 programs run
fewer than 1.5 times Rust's instructions, against 2 with 0.17.0, and six
run more than twice: `mini_browser` (2.5x), `order_book` (2.4x),
`lzw_compress` (2.3x), `sql_engine` (2.2x), `http_api` (2.1x) and
`task_pool` (2.0x).

- Every program but one runs fewer instructions. `markdown_render` runs
  80% fewer, `sort_records` 76% fewer and `graph_paths` 75% fewer.
- `docdb` runs 1.7% more. The cause was not looked for.
- `stream_io` runs fewer instructions than Rust (0.94x).
