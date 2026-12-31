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
