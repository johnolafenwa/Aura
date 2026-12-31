# Rust comparison suite

This suite answers one question: is Aura faster than Rust on programs it was
not tuned for? The [cross-language programs](../cross_language/README.md)
cannot answer it. We wrote both sides, they are small, and Aura was optimized
against them.

[Checkpoint 115](../../architecture_docs/115-rust-comparison-suite-design-checkpoint.md)
has the full plan, and
[ADR-0380](../../architecture_docs/decisions/0380-rust-comparison-suite.md)
the rules a claim must follow.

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

## The bar

[bar.json](bar.json) was fixed on 31 December 2026, before the first timing.
A claim is met only when all of this holds, on Intel, AMD and Apple chips, in
two runs on different days:

- on the fresh programs, Aura's median time is at most 0.90 of Rust's
- the 95% interval of that median stays below 1.0
- no program, public or fresh, takes more than 1.5 times Rust's time
- Aura wins more than half of the categories
- the suite has 100 public programs, 10 of them large applications, 30 fresh
  programs and 8 categories

With anything missing, the answer is "not enough evidence".

The bar first named hidden programs. They became fresh programs on the same
day, after `csv_report` and `hash_join` had been timed. No number changed.

## Fresh programs

Aura is tuned on the public programs, so the headline comes from programs
chosen after the compiler is frozen. [draw-rule.json](draw-rule.json) is the
rule. For each release that makes the claim:

1. **Freeze.** Commit `fresh/<version>/pool.json`, written by
   `python3 scripts/draw-rust-suite.py snapshot`, with the frozen commit and
   the SHA-256 of each platform's compiler. The pool is the 50 crates with the
   most recent downloads in each of ten crates.io categories.
2. **Draw.** The public random value is the drand round named in the rule. It
   does not exist yet at the freeze, and anyone can look it up afterwards.
   `order` turns it into one order per category. Take crates in that order
   until three are used. Skip one only for a reason in the rule, and write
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
python3 scripts/bench-rust-suite.py --check
python3 scripts/bench-rust-suite.py --report intel-public.json
python3 scripts/bench-rust-suite.py --suite benchmarks/rust_suite/fresh/0.20.0 --report intel-fresh.json
python3 scripts/bench-rust-suite.py --verdict *.json
```

Close other programs first. The suite is not part of `npm run ci`, which only
runs the script's own tests. Peak memory needs `/usr/bin/time`.

## Adding a program

1. Check the licence of any code or data you use. Record the source and the
   licence of each Rust version in `suite.json`.
2. Write `programs/<name>/<name>.au`, `ordinary.rs` and `expert.rs`, and add
   both Rust files as bins in `rust/Cargo.toml`. All three print the same
   line, `<name> key=value ...`.
3. Make the input from a seed, or use a file whose licence allows it.
4. Choose a `medium` size that keeps the fastest version above 50 ms.
5. Set `hot_code` to `rust_library` when most of the Aura version's time goes
   to a Rust library that Aura's runtime links, such as `regex`. Those
   programs are reported but don't count towards the bar.
6. A server prints `latency_us p50=<n> p99=<n> max=<n>` to standard error.
7. Run `--check`.

Never drop a program because Aura loses. Fix a mistake in a program in its
own commit, with the reason. If Aura cannot build the natural version, use the
nearest one that builds, say so in a comment, and report the defect.

## Programs

| Program | Category | Expert Rust |
| --- | --- | --- |
| `axum_json` | concurrency | axum 0.8.9; serde_json 1.0.158; tokio 1.55.1; hashbrown 0.17.2 |
| `blake3_hash` | encoding | blake3 1.8.9, update_rayon() on every CPU |
| `csv_report` | text | csv 1.4.0, read_byte_record into one record; hashbrown 0.17.2 |
| `fannkuch_redux` | numeric | Benchmarks Game, Rust entry by Henry Jayakusuma, adapted; rayon 1.12.0 |
| `grep_literal` | text | ripgrep: grep-searcher 0.1.17, grep-regex 0.1.14 |
| `grep_regex` | text | ripgrep: grep-searcher 0.1.17, grep-regex 0.1.14 |
| `grep_tree` | storage | ripgrep: ignore 0.4.35, grep-searcher 0.1.17, grep-regex 0.1.14 |
| `hash_join` | collections | hashbrown 0.17.2 with foldhash |
| `image_qoi` | encoding | rapid-qoi 0.6.3 |
| `image_resize` | numeric | fast_image_resize 6.2.0 |
| `json_points` | parsing | simd-json 0.19.0 with reused buffers |
| `json_typed` | parsing | simd-json 0.19.0 with borrowed text |
| `json_value` | parsing | simd-json 0.19.0, borrowed Value |
| `json_write` | encoding | serde_json 1.0.158, to_writer into one buffer |
| `k_nucleotide` | text | Benchmarks Game, Rust entry by Alexander, adapted; hashbrown 0.17.2 |
| `mandelbrot` | numeric | Benchmarks Game, Rust entry by Matt Watson and TeXitoi, adapted; rayon 1.12.0 |
| `markdown_html` | text | pulldown-cmark 0.13.6 into one buffer |
| `petgraph_components` | collections | petgraph 0.8.3, TarjanScc over Csr and UnionFind |
| `petgraph_dijkstra` | collections | petgraph 0.8.3 |
| `rapier_pyramid` | numeric | rapier2d 0.36.1, continuous collision detection off, sized up front |
| `rayon_life` | parallel | rayon 1.12.0, one reused board |
| `rayon_nbody` | parallel | rayon 1.12.0 |
| `rayon_sort` | parallel | rayon 1.12.0 |
| `redb_store` | storage | redb 5.0.1, changes in key order written into the page |
| `rhai_script` | interpreters | rhai 1.28.0, grain bytecode machine, full optimisation |
| `spectral_norm` | numeric | Benchmarks Game, Rust entry by Matt Brubeck and others, adapted; rayon 1.12.0 |
| `sql_parse` | parsing | sqlparser 0.64.0 with a reused token list and output |
| `table_group` | collections | hashbrown 0.17.2 with foldhash, and 4 threads |
| `table_join` | collections | hashbrown 0.17.2 with foldhash |
| `tantivy_search` | text | tantivy 0.27.0, no positions, queries built directly |
| `template_page` | text | minijinja 3.1.0 with converted page data and one buffer |
| `tokio_channels` | concurrency | tokio 1.55.1 |
| `tokio_echo` | concurrency | tokio 1.55.1, whole reads and reused buffers |
| `tokio_tasks` | concurrency | tokio 1.55.1 |

## First results

Measured on 31 December 2026 with the released Aura 0.19.0, on Intel Linux
containers with 4 CPUs at the `medium` size. Times are medians of 11 runs.
Two containers were used, one for each part of the programs, so compare
ratios and not times between rows. Six of the second part were timed again on
the first container, three runs each, and their ratios to ordinary Rust came
within 12%. These
are first results, not evidence for a claim.

| Program | Aura ms | Ordinary Rust ms | Expert Rust ms | Aura / ordinary | Aura / expert |
| --- | ---: | ---: | ---: | ---: | ---: |
| `rayon_sort` | 138 | 144 | 91 | 0.96x | 1.52x |
| `mandelbrot` | 425 | 427 | 102 | 1.00x | 4.18x |
| `fannkuch_redux` | 981 | 921 | 339 | 1.06x | 2.89x |
| `tokio_channels` | 232 | 194 | 111 | 1.20x | 2.10x |
| `rayon_life` | 2,183 | 1,410 | 39 | 1.55x | 56x |
| `json_value` | 172 | 106 | 83 | 1.6x | 2.1x |
| `k_nucleotide` | 412 | 236 | 123 | 1.75x | 3.35x |
| `spectral_norm` | 249 | 133 | 83 | 1.87x | 2.99x |
| `tokio_echo` | 175 | 84 | 82 | 2.10x | 2.15x |
| `petgraph_components` | 1,191 | 407 | 148 | 2.93x | 8.07x |
| `tokio_tasks` | 382 | 121 | 72 | 3.15x | 5.28x |
| `grep_regex` | 1,219 | 200 | 141 | 6.1x | 8.6x |
| `sql_parse` | 604 | 69 | 273 | 8.7x | 8.7x |
| `json_write` | 547 | 63 | 53 | 8.8x | 10x |
| `grep_literal` | 2,185 | 239 | 87 | 9.2x | 25x |
| `table_join` | 2,026 | 207 | 133 | 9.8x | 15x |
| `markdown_html` | 741 | 72 | 130 | 10x | 10x |
| `template_page` | 1,408 | 131 | 79 | 11x | 18x |
| `csv_report` | 1,264 | 119 | 83 | 11x | 15x |
| `grep_tree` | 2,140 | 163 | 180 | 13x | 13x |
| `hash_join` | 3,654 | 194 | 88 | 19x | 41x |
| `json_points` | 2,724 | 82 | 80 | 33x | 34x |
| `image_qoi` | 3,082 | 91 | 66 | 34x | 47x |
| `rayon_nbody` | 7,963 | 182 | 88 | 44x | 91x |
| `json_typed` | 4,037 | 92 | 73 | 44x | 55x |
| `table_group` | 7,381 | 126 | 78 | 59x | 95x |
| `axum_json` | 3,685 | 57 | 56 | 64x | 65x |
| `redb_store` | 4,014 | 61 | 96 | 66x | 66x |
| `tantivy_search` | 6,645 | 72 | 102 | 92x | 92x |
| `petgraph_dijkstra` * | 43,723 | 121 | 72 | 361x | 607x |
| `rapier_pyramid` * | 124,911 | 297 | 129 | 421x | 968x |
| `image_resize` * | 351,516 | 735 | 53 | 478x | 6,636x |
| `blake3_hash` * | 63,185 | 116 | 80 | 546x | 795x |
| `rhai_script` * | 117,274 | 124 | 88 | 946x | 1,333x |

\* One Aura run, because it takes minutes.

Aura is 4% ahead of ordinary Rust on `rayon_sort`, level on `mandelbrot` and
behind on the other 32. The median program takes about 10.5 times ordinary
Rust's time and 16.5 times expert Rust's. Eighteen programs take more than ten
times as long as ordinary Rust. The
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
