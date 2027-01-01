# Rust comparison suite

This suite answers one question: is Aura faster than Rust on programs it was
not tuned for? The [cross-language programs](../cross_language/README.md)
cannot answer it. We wrote both sides, they are small, and Aura was optimized
against them.

[Checkpoint 115](../../architecture_docs/115-rust-comparison-suite-design-checkpoint.md)
has the full plan, and
[ADR-0380](../../architecture_docs/decisions/0380-rust-comparison-suite.md)
the rules a claim must follow.

## Three groups

| Group | Goal | Job |
| --- | ---: | --- |
| Feature tests | 200 | small programs that combine language features, to find the cases where Aura is suddenly 10 or 100 times slower |
| Known real programs | 200 | well-known programs, wide coverage and 20 large applications |
| Fresh programs | 100 for each release that makes the claim | chosen and written after the compiler is frozen, and measured once |

Aura is tuned on the first two groups. **A public speed claim comes only from
the fresh programs.** Half of the known and of the fresh programs are ML
systems: `"field": "ml"` in the manifest, against `general`.

[ADR-0381](../../architecture_docs/decisions/0381-five-hundred-programs.md)
has the reasons.

## What is compared

Every program has one Aura version and two Rust versions.

- **Ordinary Rust** is what a Rust programmer writes first, with the crates
  they would normally pick. It works the same way as the Aura version, so that
  this comparison is between languages and not between methods.
- **Expert Rust** is the fastest version we can find, by any method. It comes
  from a well-known project or its performance guide where one exists. When
  the ordinary version turns out faster, that is the time to beat.

Both use Rust's release build with `lto = "fat"` and one codegen unit.
Overflow checks are off, as they are by default. The Aura version is ordinary
Aura built with plain `aura build`.

"Faster than ordinary Rust" and "faster than expert Rust" are separate
claims. A result for one is never quoted for the other.

Where people do the same job with another tool, such as PyTorch or Hugging
Face tokenizers, an ML program names it as its `tool`. That result is shown
beside the Rust ones and never enters a Rust ratio. Programs that run on a GPU
have their own report, because there the GPU does most of the work.

## The bar

[bar.json](bar.json) was fixed on 31 December 2026, before the first timing,
and raised on the same day when the suite grew. A claim is met only when all
of this holds, on Intel, AMD and Apple chips, in two runs on different days:

- on the fresh programs, Aura's median time is at most 0.90 of Rust's
- the 95% interval of that median stays below 1.0
- the median of the fresh ML programs is below 1.0, and so is the median of
  the fresh general ones
- no known or fresh program takes more than 1.5 times Rust's time
- Aura wins more than half of the categories
- there are 100 fresh programs, 50 of them ML systems, and 180 known ones, 20
  of them large applications, in 8 categories

Feature tests are published, but no rule of the bar looks at them.

With anything missing, the answer is "not enough evidence".

The bar first named hidden programs. They became fresh programs on the same
day, after `csv_report` and `hash_join` had been timed. No number changed then.

## Fresh programs

Aura is tuned on the public programs, so the headline comes from programs
chosen after the compiler is frozen. [draw-rule.json](draw-rule.json) is the
rule. For each release that makes the claim:

1. **Freeze.** Commit `fresh/<version>/pool.json`, written by
   `python3 scripts/draw-rust-suite.py snapshot`, with the frozen commit and
   the SHA-256 of each platform's compiler. There are 20 pools of 100 crates,
   the ones with the most recent downloads: ten crates.io categories for
   general programs, and ten keywords such as `tokenizer` for ML systems.
2. **Draw.** The public random value is the drand round named in the rule. It
   does not exist yet at the freeze, and anyone can look it up afterwards.
   `order` turns it into one order per pool. Take crates in that order until
   five are used. Skip one only for a reason in the rule, and write
   down why. "Aura is slow at this" and "Aura cannot do this" are not reasons.
3. **Specify.** The job is the first example in the crate's README, at its
   newest version on the freeze date, that computes a result, scaled up by an
   input size. Commit `draw.json` and one specification per program before
   writing any of them.
4. **Write.** The authors have not worked on Aura's speed. Expert Rust uses the
   drawn crate. Check only output until every program is committed. The first
   timing sets the `medium` sizes, from the Rust versions alone.
5. **Measure.** Run the frozen compiler on every platform on two days. After
   the first Aura timing, a program changes only to correct wrong output, and
   both results are published.
6. **Publish.** Every result is published, whether or not the claim is met.
   There is one draw for each freeze. A changed compiler needs a new freeze
   and a new draw.
7. **Retire.** The programs join the public suite, and the next release draws
   new ones.

`draw-rust-suite.py check fresh/<version>` verifies steps 1 to 3. A program
that Aura cannot build stays in the set as a failure, which blocks the claim.

## Running

```sh
cargo build --release -p aura
python3 scripts/bench-rust-suite.py --check --group all
python3 scripts/bench-rust-suite.py --report known.json
python3 scripts/bench-rust-suite.py --group features --report features.json
python3 scripts/bench-rust-suite.py --tools-python ~/tools/bin/python --report ml.json
python3 scripts/bench-rust-suite.py --scores known.json --before older.json
python3 scripts/bench-rust-suite.py --suite benchmarks/rust_suite/fresh/0.20.0 --report fresh.json
python3 scripts/bench-rust-suite.py --verdict *.json
```

Close other programs first. Peak memory needs `/usr/bin/time`. `--shard 1/8`
runs an eighth of the programs, and `--merge` joins the reports.

`--scores` prints one row for each field and category: the medians against
ordinary and expert Rust, how far behind the slowest 10% are, memory, 99th
percentile response times and the usual tool. Quote those rows, not one
median for everything.

Each pull request runs `--sample`: the programs in [sample.json](sample.json),
about a minute after the Rust build. It fails on wrong output, or when a
program takes twice as long against ordinary Rust as the ratio written there.
When Aura gets faster, lower those ratios. `null` means that only the output is
checked. All known programs and feature tests run once a week in
`.github/workflows/rust-suite.yml`.

## Adding a program

1. Check the licence of any code or data you use. Record the source and the
   licence of each Rust version in `suite.json`, or in a file of the same
   shape in `parts/`. The runner reads them all.
2. Write `programs/<name>/<name>.au`, `ordinary.rs` and `expert.rs`, and add
   both Rust files as bins in `rust/Cargo.toml`. All three print the same
   line, `<name> key=value ...`.
   When Aura uses light tasks, Rust uses Tokio tasks and Tokio's queues and
   sockets, not one operating system thread per task.
3. Make the input from a seed, or use a file whose licence allows it.
4. Choose a `medium` size that keeps the fastest version above 50 ms.
5. Set `hot_code` to `rust_library` when most of the Aura version's time goes
   to a Rust library that Aura's runtime links, such as `regex`. Those
   programs are reported but don't count towards the bar.
6. A server prints `latency_us p50=<n> p99=<n> max=<n>` to standard error.
7. For an ML program, set `field` to `ml`. If it names a `tool`, write
   `programs/<name>/tool.py`. It takes the same arguments and prints the same
   line. It and the Rust and Aura versions also print `work_s <seconds>` to
   standard error: the time of the work itself, without starting Python,
   importing packages or making the input. The tool's ratio uses that time.
   Every package has an exact version, and a tool from Python's own library
   lists none. `"device": "gpu"` marks a program that needs a GPU. It may leave
   out Rust, and then needs a tool.
8. Run `--check`.

Never drop a program because Aura loses. Fix a mistake in a program in its
own commit, with the reason. If Aura cannot build the natural version, use the
nearest one that builds, say so in a comment, and report the defect.

## Adding a feature test

Write `features/<name>.au` and `features/<name>.rs`, add the name to
`features/main.rs`, and describe it in `parts/features.json` with
`"tier": "feature"` and the list of `features` it combines. There is one Rust
version, in one binary for all tests. `medium` does exactly four times the work
of `small`. The runner times both, and shows when Aura's time grows faster than
Rust's, which is how a hidden copy looks. A test that takes over 60 seconds is
recorded as failed, and the others still run.

## Programs

| Program | Category | Expert Rust |
| --- | --- | --- |
| `axum_json` | concurrency | axum 0.8.9; serde_json 1.0.158; tokio 1.55.1; hashbrown 0.17.2 |
| `blake3_hash` | encoding | blake3 1.8.9, update_rayon() on every CPU |
| `build_order` | collections | Written here; hashbrown 0.17.2 |
| `churn_regression` | numeric | wide 1.8.0 |
| `columnar_pipeline` | collections | Written here from SPEC.md with SIMD and packed keys; memchr 2.8.4, crc32fast 1.5.6, mimalloc 3.7.3 |
| `csv_report` | text | csv 1.4.0, read_byte_record into one record; hashbrown 0.17.2 |
| `decimal_invoices` | numeric | Written here, whole cents |
| `edit_distance` | text | rapidfuzz 0.5.0 |
| `endless_life` | collections | Written here, 64 cells at a time |
| `event_stream` | collections | Written here; itoa 1.0.19 |
| `fannkuch_redux` | numeric | Benchmarks Game, Rust entry by Henry Jayakusuma, adapted; rayon 1.12.0 |
| `fft_spectrum` | numeric | rustfft 6.4.1 |
| `filtered_cosine_top_k` | numeric | Written here, eight documents at a time |
| `formula_slope` | memory | Written here, one flat list of nodes |
| `gradient_boosted_stumps` | numeric | Written here, sorted columns and blocks of gains |
| `grep_literal` | text | ripgrep: grep-searcher 0.1.17, grep-regex 0.1.14 |
| `grep_regex` | text | ripgrep: grep-searcher 0.1.17, grep-regex 0.1.14 |
| `grep_tree` | storage | ripgrep: ignore 0.4.35, grep-searcher 0.1.17, grep-regex 0.1.14 |
| `hash_join` | collections | hashbrown 0.17.2 with foldhash |
| `heat_grid` | numeric | Written here, whole rows of f64 |
| `http_request_head_parser` | parsing | memchr 2.8.4, borrowed text |
| `huffman_pack` | text | Written here |
| `image_qoi` | encoding | rapid-qoi 0.6.3 |
| `image_resize` | numeric | fast_image_resize 6.2.0 |
| `json_points` | parsing | simd-json 0.19.0 with reused buffers |
| `json_typed` | parsing | simd-json 0.19.0 with borrowed text |
| `json_value` | parsing | simd-json 0.19.0, borrowed Value |
| `json_write` | encoding | serde_json 1.0.158, to_writer into one buffer |
| `k_nucleotide` | text | Benchmarks Game, Rust entry by Alexander, adapted; hashbrown 0.17.2 |
| `line_wrap` | text | Written here |
| `log_scan` | text | Written here, no regular expression; memchr 2.8.4; hashbrown 0.17.2 |
| `lu_solve` | numeric | Written here, blocked; matrixmultiply 0.3.11 |
| `mandelbrot` | numeric | Benchmarks Game, Rust entry by Matt Watson and TeXitoi, adapted; rayon 1.12.0 |
| `mark_sweep` | memory | Written here |
| `markdown_html` | text | pulldown-cmark 0.13.6 into one buffer |
| `masked_softmax_attention` | numeric | Written here, sixteen sums at a time |
| `miller_rabin` | numeric | Written here, Montgomery form |
| `option_prices` | numeric | wide 1.8.0 |
| `orbit_solver` | numeric | Written here |
| `order_sort` | collections | Written here |
| `payroll_run` | text | Written here, one output buffer |
| `petgraph_components` | collections | petgraph 0.8.3, TarjanScc over Csr and UnionFind |
| `petgraph_dijkstra` | collections | petgraph 0.8.3 |
| `photo_turn` | memory | Written here, small squares in one pass |
| `pi_digits` | numeric | dashu-int 0.6.5 |
| `plan_graph_executor` | collections | Written here, reused lists and packed queue entries |
| `pratt_parser_and_folding` | parsing | Written here, reused list of nodes; itoa 1.0.19 |
| `price_rules` | collections | Written here, rules as plain numbers |
| `prime_sieve` | numeric | primal 0.3.3 |
| `quadtree_neighbours` | memory | Written here, a flat tree built at once |
| `rapier_pyramid` | numeric | rapier2d 0.36.1, continuous collision detection off, sized up front |
| `rayon_life` | parallel | rayon 1.12.0, one reused board |
| `rayon_nbody` | parallel | rayon 1.12.0 |
| `rayon_sort` | parallel | rayon 1.12.0 |
| `redb_store` | storage | redb 5.0.1, changes in key order written into the page |
| `repeated_text` | text | divsufsort 2.0.0 |
| `request_window` | collections | Written here |
| `rhai_script` | interpreters | rhai 1.28.0, grain bytecode machine, full optimisation |
| `room_bookings` | collections | Written here |
| `sales_groups` | collections | Written here; hashbrown 0.17.2; itoa 1.0.19 |
| `score_tree` | memory | Written here, sorted blocks |
| `shape_scene` | collections | Written here |
| `shard_placement_planner` | collections | hashbrown 0.17.2; itoa 1.0.19; one output buffer |
| `spectral_norm` | numeric | Benchmarks Game, Rust entry by Matt Brubeck and others, adapted; rayon 1.12.0 |
| `spelling_corrector` | text | Written here, words packed into integers |
| `sql_database` | storage | Written here from SPEC.md with an arena; bumpalo 3.20.4, hashbrown 0.17.2, crc32fast 1.5.6, memmap2 0.9.12 |
| `sql_parse` | parsing | sqlparser 0.64.0 with a reused token list and output |
| `stock_report` | text | Written here |
| `table_group` | collections | hashbrown 0.17.2 with foldhash, and 4 threads |
| `table_join` | collections | hashbrown 0.17.2 with foldhash |
| `tag_search` | collections | Written here, one bit for each picture and tag |
| `tantivy_search` | text | tantivy 0.27.0, no positions, queries built directly |
| `template_page` | text | minijinja 3.1.0 with converted page data and one buffer |
| `tokio_channels` | concurrency | tokio 1.55.1 |
| `tokio_echo` | concurrency | tokio 1.55.1, whole reads and reused buffers |
| `tokio_tasks` | concurrency | tokio 1.55.1 |
| `undo_history` | memory | Written here, only what changed |
| `unicode_clean` | text | Written here |
| `word_counts` | text | Written here; hashbrown 0.17.2 |
| `word_trie` | memory | Written here, a sorted list |
| `external_sort` | storage | Written here, binary runs with a heap merge |
| `log_rotation` | storage | Written here, reused record buffer and byte scanning |
| `archive_catalog` | storage | Written here, reused buffers and byte field decoding |
| `journal_replay` | storage | Written here, byte scanner and fixed transaction buffer |
| `duplicate_files` | storage | Written here, content hash table with exact equality |
| `snapshot_sync` | storage | Written here, buffered copies from the comparison and a directory index |
| `cache_proxy` | networking | Written here, direct cache slots and reused origin buffers; tokio 1.55.1 |
| `lease_server` | networking | Written here, indexed lease slots and borrowed commands; tokio 1.55.1 |
| `metric_ingest` | networking | Written here, rolling sums in fixed rings; tokio 1.55.1 |
| `parcel_router` | networking | Written here, prefix arrays by depth; tokio 1.55.1 |
| `token_gateway` | networking | Written here, fixed buckets and byte parsing; tokio 1.55.1 |
| `dispatch_board` | concurrency | Written here. Reused deadline buckets and four persistent workers |
| `claim_pool` | concurrency | Written here. Parallel batches of independent policies |
| `inventory_shards` | concurrency | Written here. Batched transfers to stock owners |
| `sensor_ingest` | concurrency | Written here. Four fused stream processors |
| `fleet_exchange` | concurrency | Written here. Four territories with local transfers and unbounded boundary links |
| `trace_fanout` | concurrency | Written here. Shared event batches and six consumers |
| `route_length` | ffi | Written here, integer squared distances before square root |
| `sound_meter` | ffi | Written here, precomputed decibel table for 15-bit amplitudes |
| `packet_crc` | ffi | Written here, reused packet buffer and zlib |
| `backup_filter` | ffi | Written here, match fixed backup policy on structured fields |
| `subnet_report` | ffi | Written here, classify host fields before text formatting |
| `message_broker` | networking | Written here from SPEC.md, partial delivery selection, direct checkpoints and buffered replies; tokio 1.55.1 |
| `rill_compiler` | parsing | Written here from SPEC.md, register bytecode |
| `session_service` | concurrency | Written here from SPEC.md, indexed storage and buffered I/O; tokio 1.55.1 |
| `settlement_sim` | collections | Written here from SPEC.md, cached routes, sliding-window cargo choices and grouped tile checksums |
| `positional_search` | text | Written here from SPEC.md, cached posting scores, sorted merges and candidate filtering |
| `document_layout` | text | Written here from SPEC.md, short-line layout and streaming display checksums |
| `revision_store` | storage | Written here from SPEC.md, sorted copy-on-write snapshots and a first-parent delta pack |
| `script_interpreter` | interpreters | Written here from SPEC.md, contiguous binding arenas, resolved slots and direct property access |

## First results

Measured on 31 December 2026 with the released Aura 0.19.0, on Intel Linux
containers with 4 CPUs at the `medium` size. Times are medians of 11 runs.
Several containers were used, so compare ratios and not times between rows. Six
programs were timed on both, and their ratios to ordinary Rust came within
12%. These are first results, not evidence for a claim.

| Program | Aura ms | Ordinary Rust ms | Expert Rust ms | Aura / ordinary | Aura / expert |
| --- | ---: | ---: | ---: | ---: | ---: |
| `heat_grid` † | 374 | 394 | 82 | 0.95x | 4.58x |
| `rayon_sort` | 138 | 144 | 91 | 0.96x | 1.52x |
| `huffman_pack` † | 249 | 256 | 114 | 0.97x | 2.17x |
| `mandelbrot` | 425 | 427 | 102 | 1.00x | 4.18x |
| `fannkuch_redux` | 981 | 921 | 339 | 1.06x | 2.89x |
| `tokio_channels` | 232 | 194 | 111 | 1.20x | 2.10x |
| `churn_regression` † | 644 | 533 | 85 | 1.21x | 7.55x |
| `pi_digits` † | 337 | 249 | 87 | 1.35x | 3.86x |
| `rayon_life` | 2,183 | 1,410 | 39 | 1.55x | 56x |
| `json_value` | 172 | 106 | 83 | 1.6x | 2.1x |
| `k_nucleotide` | 412 | 236 | 123 | 1.75x | 3.35x |
| `log_scan` † | 626 | 340 | 93 | 1.84x | 6.72x |
| `spectral_norm` | 249 | 133 | 83 | 1.87x | 2.99x |
| `build_order` † | 1,450 | 756 | 72 | 1.92x | 20x |
| `edit_distance` † | 4,363 | 2,216 | 85 | 1.97x | 51x |
| `tag_search` * | 10,006 | 4,972 | 94 | 2.01x | 106x |
| `tokio_echo` | 175 | 84 | 82 | 2.10x | 2.15x |
| `stock_report` † | 592 | 223 | 90 | 2.66x | 6.56x |
| `petgraph_components` | 1,191 | 407 | 148 | 2.93x | 8.07x |
| `tokio_tasks` | 382 | 121 | 72 | 3.15x | 5.28x |
| `sales_groups` † | 1,181 | 363 | 109 | 3.25x | 11x |
| `line_wrap` † | 996 | 255 | 107 | 3.91x | 9.31x |
| `undo_history` * | 19,489 | 4,492 | 102 | 4.34x | 192x |
| `decimal_invoices` * | 12,554 | 2,438 | 91 | 5.15x | 138x |
| `word_counts` † | 1,410 | 235 | 100 | 5.99x | 14x |
| `grep_regex` | 1,219 | 200 | 141 | 6.1x | 8.6x |
| `orbit_solver` † | 1,384 | 211 | 94 | 6.55x | 15x |
| `unicode_clean` † | 1,298 | 180 | 96 | 7.22x | 14x |
| `json_write` | 547 | 63 | 53 | 8.8x | 10x |
| `sql_parse` | 604 | 69 | 273 | 8.7x | 8.7x |
| `grep_literal` | 2,185 | 239 | 87 | 9.2x | 25x |
| `table_join` | 2,026 | 207 | 133 | 9.8x | 15x |
| `markdown_html` | 741 | 72 | 130 | 10x | 10x |
| `lu_solve` † | 4,403 | 419 | 87 | 11x | 51x |
| `csv_report` | 1,264 | 119 | 83 | 11x | 15x |
| `template_page` | 1,408 | 131 | 79 | 11x | 18x |
| `repeated_text` † | 4,830 | 413 | 93 | 12x | 52x |
| `grep_tree` | 2,140 | 163 | 180 | 13x | 13x |
| `fft_spectrum` † | 7,311 | 555 | 105 | 13x | 70x |
| `event_stream` † | 10,549 | 623 | 104 | 17x | 102x |
| `hash_join` | 3,654 | 194 | 88 | 19x | 41x |
| `option_prices` † | 2,445 | 124 | 78 | 20x | 31x |
| `price_rules` † | 4,075 | 184 | 138 | 22x | 29x |
| `word_trie` * | 19,243 | 855 | 69 | 22x | 280x |
| `order_sort` * | 11,312 | 451 | 109 | 25x | 103x |
| `prime_sieve` * | 20,954 | 834 | 109 | 25x | 193x |
| `formula_slope` * | 36,651 | 1,427 | 112 | 26x | 328x |
| `columnar_pipeline` † | 22,836 | 704 | 129 | 32x | 177x |
| `json_points` | 2,724 | 82 | 80 | 33x | 34x |
| `image_qoi` | 3,082 | 91 | 66 | 34x | 47x |
| `endless_life` * | 174,079 | 4,083 | 119 | 43x | 1,464x |
| `rayon_nbody` | 7,963 | 182 | 88 | 44x | 91x |
| `json_typed` | 4,037 | 92 | 73 | 44x | 55x |
| `sql_database` † | 16,207 | 322 | 59 | 50x | 272x |
| `table_group` | 7,381 | 126 | 78 | 59x | 95x |
| `axum_json` | 3,685 | 57 | 56 | 64x | 65x |
| `redb_store` | 4,014 | 61 | 96 | 66x | 66x |
| `tantivy_search` | 6,645 | 72 | 102 | 92x | 92x |
| `miller_rabin` * | 26,431 | 193 | 104 | 137x | 253x |
| `shape_scene` * | 43,078 | 307 | 87 | 140x | 497x |
| `photo_turn` * | 34,929 | 124 | 103 | 282x | 338x |
| `petgraph_dijkstra` * | 43,723 | 121 | 72 | 361x | 607x |
| `rapier_pyramid` * | 124,911 | 297 | 129 | 421x | 968x |
| `image_resize` * | 351,516 | 735 | 53 | 478x | 6,636x |
| `blake3_hash` * | 63,185 | 116 | 80 | 546x | 795x |
| `request_window` * | 80,382 | 143 | 108 | 561x | 742x |
| `rhai_script` * | 117,274 | 124 | 88 | 946x | 1,333x |
| `score_tree` * | >1,800,000 | 818 | 91 | >2,200x | >19,695x |
| `room_bookings` * | >1,800,000 | 301 | 99 | >5,985x | >18,162x |
| `mark_sweep` * | >1,800,000 | 145 | 104 | >12,382x | >17,391x |

\* One Aura run, because it is slow, often with two other programs running on
their own CPUs. A `>` marks a run that was stopped after 30 minutes.

† Median of 5 runs, or 3 for `sql_database` and `columnar_pipeline`.

Aura is 3% to 5% ahead of ordinary Rust on `heat_grid`, `rayon_sort` and
`huffman_pack`, which is within the noise, level on `mandelbrot`, and behind on
the other 66. It is behind expert Rust on all 70. The median program takes
about 10.7 times ordinary Rust's time and 44 times expert Rust's. Thirty-eight
programs take more than ten times as long as ordinary Rust. The
[work note](../../work/2026-12-31-rust-comparison-suite.md) has the causes
found so far.

`rapier_pyramid`, `tantivy_search` and `redb_store` first had the crate as
their ordinary Rust. The crates use other methods than the Aura versions, so
those files were rewritten on the same day, after a first timing, to do what
the Aura version does. Aura's ratio fell for the physics and rose for the
other two. In those two the plain version is also faster than the crate, which
does more work, so it is the time to beat for both claims.

`blake3_hash`, `image_qoi`, `image_resize`, `markdown_html`, `sql_parse` and
`template_page` were changed in the same way. `markdown_html`, `sql_parse` and
`grep_tree` are also faster in plain Rust than with the crate. The JSON programs
call each language's usual JSON library, so Aura's library is part of what they
measure.

Four of the wide-coverage programs use a crate in ordinary Rust where Aura uses
its standard library: `bigdecimal` for `decimal_invoices`, `ndarray` for
`heat_grid` and `churn_regression`, and `num-bigint` for `pi_digits`. Those do
the same job in the same way. `pi_digits` and `log_scan` spend their time in Rust
libraries that Aura links, so they don't count towards the bar.

`sql_database` and `columnar_pipeline` are the first large applications, about
7,000 and 6,400 lines of Aura. All versions follow the `SPEC.md` next to each
one. `python3 programs/<name>/run_tests.py <binary>` runs their test scripts,
which `--check` does not.

## First results of the ML programs

Measured on 31 December 2026 with the first speed branch (`dd4efafe`), not the
released Aura, on one Intel Linux container with 4 CPUs at the `medium` size.
Times are medians of 3 runs. Most programs that use one CPU ran three at a time,
each on its own CPU, so expect noise of 20% or more. These are first results,
not evidence for a claim. A ratio below 1 means Aura is faster. The tool is
PyTorch, Hugging Face tokenizers or another program that people use for the job,
and its ratio leaves out start-up and making the input. "All" and the areas are
medians of the programs that finished. Five programs took Aura over 60 seconds,
so every median here is a little kinder to Aura than it should be.

| Area | Programs | Timed | Aura / ordinary | Aura / expert | Aura / tool |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tokenizers | 12 | 11 | 4.2x | 15.9x | 1.4x |
| Data loading | 12 | 11 | 4.0x | 10.1x | 1.4x |
| Model weights | 10 | 10 | 4.0x | 11.2x | 4.8x |
| Tensor maths | 14 | 13 | 2.5x | 14.1x | 3.5x |
| Training | 14 | 12 | 3.8x | 10.5x | 6.1x |
| Serving | 14 | 14 | 5.6x | 21.3x | 1.6x |
| Search | 8 | 8 | 3.0x | 10.9x | 2.8x |
| Agents | 8 | 8 | 5.6x | 11.6x | 10.2x |
| All | 92 | 87 | 3.8x | 12.4x | 3.1x |

| Program | Area | Aura ms | Aura / ordinary | Aura / expert | Aura / tool |
| --- | --- | ---: | ---: | ---: | ---: |
| `speculative_decode` | Serving | 1,140 | 0.82x | 5.96x |  |
| `flat_search` | Search | 3,143 | 1.29x | 9.84x | 4.13x |
| `quantize_int8` | Model weights | 1,653 | 1.35x | 12x | 3.21x |
| `llama_generate` | Serving | 429 | 1.45x | 1.93x | 1.60x |
| `tensor_rename` | Model weights | 909 | 1.51x | 8.39x |  |
| `tree_search` | Agents | 1,381 | 1.51x | 7.38x |  |
| `conv2d` | Tensor maths | 2,941 | 1.53x | 24x | 38x |
| `gaussian_mixture` | Training | 957 | 1.54x | 6.16x |  |
| `rotary_positions` | Tensor maths | 1,226 | 1.55x | 5.48x | 1.98x |
| `layer_norm` | Tensor maths | 3,807 | 1.59x | 11x | 2.41x |
| `sampling_filters` | Serving | 5,119 | 1.90x | 37x | 2.48x |
| `matrix_factorization` | Training | 1,529 | 1.93x | 6.73x |  |
| `eval_report` | Agents | 579 | 2.00x | 3.45x |  |
| `weighted_sampler` | Data loading | 385 | 2.10x | 3.60x |  |
| `rank_fusion` | Search | 3,408 | 2.11x | 11x |  |
| `softmax_rows` | Tensor maths | 3,184 | 2.11x | 18x | 4.01x |
| `conversation_memory` | Agents | 1,944 | 2.15x | 9.22x |  |
| `quality_filter` | Tokenizers | 1,685 | 2.22x | 5.38x |  |
| `request_router` | Serving | 2,355 | 2.26x | 7.11x |  |
| `logistic_regression` | Training | 280 | 2.31x | 1.96x | 0.28x |
| `tar_shards` | Data loading | 1,211 | 2.34x | 3.02x | 0.19x |
| `chat_template` | Tokenizers | 3,200 | 2.35x | 2.93x | 0.36x |
| `pooling` | Tensor maths | 2,112 | 2.36x | 5.96x | 0.84x |
| `text_scores` | Tokenizers | 2,651 | 2.38x | 31x | 1.40x |
| `scatter_reduce` | Tensor maths | 1,820 | 2.41x | 14x | 0.91x |
| `ivf_search` | Search | 3,832 | 2.41x | 21x |  |
| `document_chunks` | Search | 2,594 | 2.45x | 5.03x |  |
| `quantize_q4` | Model weights | 1,379 | 2.49x | 5.11x | 1.55x |
| `cross_entropy` | Tensor maths | 2,641 | 2.50x | 14x | 1.57x |
| `kmeans` | Training | 2,586 | 2.65x | 9.95x |  |
| `policy_gradient` | Training | 6,273 | 2.90x | 8.52x |  |
| `cnn_train` | Training | 4,826 | 3.05x | 11x | 4.69x |
| `shard_planner` | Model weights | 2,851 | 3.14x | 25x |  |
| `jsonl_to_shards` | Data loading | 946 | 3.15x | 4.81x |  |
| `prefix_cache` | Serving | 4,452 | 3.24x | 6.82x |  |
| `sequence_packing` | Data loading | 986 | 3.27x | 10x |  |
| `image_batches` | Data loading | 1,206 | 3.32x | 7.58x | 1.43x |
| `cholesky_solve` | Tensor maths | 1,742 | 3.49x | 4.54x | 1.43x |
| `binary_search_rerank` | Search | 3,480 | 3.49x | 10x | 1.49x |
| `embedding_bag` | Tensor maths | 1,042 | 3.57x | 4.26x | 3.49x |
| `tool_call_parser` | Agents | 1,102 | 3.57x | 5.30x |  |
| `near_duplicates` | Tokenizers | 2,196 | 3.61x | 6.60x | 0.89x |
| `safetensors_load` | Model weights | 1,005 | 3.74x | 4.79x | 9.95x |
| `wordpiece_encode` | Tokenizers | 2,333 | 3.83x | 16x | 3.41x |
| `bm25_search` | Search | 6,206 | 3.89x | 7.35x |  |
| `beam_search` | Serving | 2,554 | 4.03x | 6.10x |  |
| `mel_spectrogram` | Data loading | 5,752 | 4.03x | 39x | 24x |
| `completions_api` | Serving | 4,887 | 4.14x | 9.45x | 0.72x |
| `bpe_stream_decode` | Tokenizers | 2,131 | 4.22x | 16x | 1.16x |
| `product_quantization` | Search | 5,589 | 4.27x | 19x |  |
| `lora_merge` | Model weights | 3,970 | 4.28x | 5.38x | 5.55x |
| `hnsw_search` | Search | 8,993 | 4.55x | 15x |  |
| `gguf_index` | Model weights | 2,570 | 4.59x | 11x | 0.05x |
| `lstm_train` | Training | 3,441 | 4.62x | 14x | 7.55x |
| `token_windows` | Data loading | 1,366 | 4.75x | 9.44x | 0.60x |
| `unigram_encode` | Tokenizers | 2,613 | 4.87x | 27x | 2.98x |
| `adamw_steps` | Training | 1,728 | 5.20x | 10x | 1.77x |
| `prefetch_pipeline` | Data loading | 1,381 | 6.18x | 23x |  |
| `ngram_model` | Tokenizers | 5,619 | 6.67x | 15x |  |
| `matmul_f32` | Tensor maths | 5,076 | 6.87x | 12x | 21x |
| `graph_executor` | Serving | 11,363 | 7.05x | 60x |  |
| `half_floats` | Model weights | 6,679 | 7.28x | 35x | 4.09x |
| `trace_analysis` | Agents | 2,178 | 7.63x | 14x |  |
| `graph_optimizer` | Serving | 2,943 | 8.15x | 28x |  |
| `shuffle_buffer` | Data loading | 3,154 | 8.50x | 25x |  |
| `ring_allreduce` | Training | 2,237 | 8.50x | 11x |  |
| `block_allocator` | Serving | 8,089 | 9.54x | 15x |  |
| `tape_autograd` | Training | 5,226 | 9.90x | 19x | 11x |
| `safetensors_save` | Model weights | 9,015 | 10x | 17x | 81x |
| `exact_substring_dedup` | Tokenizers | 2,947 | 10x | 19x |  |
| `feature_join` | Data loading | 8,365 | 11x | 81x | 35x |
| `char_transformer` | Training | 7,217 | 11x | 19x | 13x |
| `int8_matmul` | Tensor maths | 10,287 | 12x | 78x | 80x |
| `attention_cpu` | Tensor maths | 6,095 | 13x | 18x | 21x |
| `moe_routing` | Tensor maths | 5,963 | 14x | 22x | 19x |
| `continuous_batching` | Serving | 4,971 | 14x | 37x |  |
| `boosted_trees` | Training | 16,936 | 15x | 55x |  |
| `bpe_train` | Tokenizers | 6,198 | 15x | 69x |  |
| `schema_validator` | Agents | 4,404 | 15x | 17x | 0.60x |
| `workflow_graph` | Agents | 19,686 | 17x | 65x |  |
| `latency_metrics` | Serving | 32,746 | 23x | 34x |  |
| `checkpoint_average` | Model weights | 21,508 | 24x | 26x | 54x |
| `arena_ratings` | Agents | 16,544 | 30x | 129x | 20x |
| `bpe_encode` | Tokenizers | 36,222 | 40x | 453x | 412x |
| `sse_stream` | Serving | 17,617 | 45x | 47x |  |
| `length_buckets` | Data loading | 21,703 | 117x | 233x |  |
| `rate_limits` | Serving | 49,768 | 169x | 170x |  |
| `json_grammar_mask` | Tokenizers | over 60,000 | | | |
| `csv_features` | Data loading | over 60,000 | | | |
| `topk_rows` | Tensor maths | over 60,000 | | | |
| `scalar_autograd` | Training | over 60,000 | | | |
| `word_vectors` | Training | over 60,000 | | | |

The large ML applications, measured the same way. `vector_database` ran at
`small`: one run at `medium` took Aura 159 seconds against 1.0 for ordinary Rust.

| Application | Area | Aura ms | Aura / ordinary | Aura / expert |
| --- | --- | ---: | ---: | ---: |
| `autograd_compiler` | Training | 3,901 | 5.93x | 34x |
| `model_converter` | Model weights | 4,188 | 9.02x | 29x |
| `llm_server` | Serving | 12,767 | 11x | 75x |
| `vector_database` | Search | 6,708 | 32x | 73x |
| `tokenizer_trainer` | Tokenizers | 3,892 | 4.09x | 32x |
| `training_run` | Training | 4,401 | 5.38x | 22x |
| `data_loader_service` | Data loading | 9,150 | 17x | 65x |
| `agent_runtime` | Agents | 9,689 | 15x | 83x |
| `experiment_tracker` | Training | 3,595 | 11x | 27x |
| `feature_store` | Data loading | 8,272 | 5.18x | 29x |
