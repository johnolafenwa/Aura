# Rust Comparison Suite

The suite that decides whether Aura may be called faster than Rust.
[ADR-0380](decisions/0380-rust-comparison-suite.md) has the rules, and the
[suite's README](../benchmarks/rust_suite/README.md) says how to run it.

## Parts

| Part | Programs | What it shows |
| --- | --- | --- |
| Feature tests | 200 | which combinations of language features are suddenly slow. They never count towards a claim |
| ML systems | about 100, 10 of them large applications | tokenizers, data loading, weights, batching, serving, tensors, training, vector search, agents |
| Well-known programs | about 30 | Aura against Rust that experts wrote and many people use |
| Large applications | 10 or more, each at least 5,000 lines of Aura | costs that small loops hide |
| Wide coverage | about 60 | number crunching, text, collections, memory, files, networking, many tasks, calling C |
| Fresh programs | 100 for each release that makes the claim, half of them ML systems | whether the result holds on code nobody tuned for |

All but the fresh ones are public from the start. The known real programs, which
are all but the first and last row, number about 200, 20 of them large
applications. [ADR-0381](decisions/0381-five-hundred-programs.md) has the reasons.

## Well-Known Programs

Aura is compared with the project's own code. The expert version calls the
crate, and the Aura version does the same job in Aura. Candidates, with the
licence each crate declares on crates.io on 31 December 2026:

| Work | Expert Rust | Licence |
| --- | --- | --- |
| searching files | ripgrep 16.0.0 | Unlicense OR MIT |
| JSON | serde_json 1.0.158, simd-json 0.19.0 | MIT OR Apache-2.0 |
| CSV | csv 1.4.0 | Unlicense OR MIT |
| hash tables | hashbrown 0.17.2 | MIT OR Apache-2.0 |
| tasks and TCP | tokio 1.55.1 | MIT |
| HTTP service | axum 0.8.9 on hyper 1.13.1 | MIT |
| table queries | hashbrown 0.17.2, faster here than polars 0.55.2 | MIT OR Apache-2.0 |
| Markdown | pulldown-cmark 0.13.6 | MIT |
| graphs | petgraph 0.8.3 | MIT OR Apache-2.0 |
| parallel loops | rayon 1.12.0 | MIT OR Apache-2.0 |
| embedded database | redb 5.0.1 | MIT OR Apache-2.0 |
| full-text search | tantivy 0.27.0 | MIT |
| SQL parsing | sqlparser 0.64.0 | Apache-2.0 |
| scripting language | rhai 1.28.0 | MIT OR Apache-2.0 |
| physics | rapier2d 0.36.1 | Apache-2.0 |
| templates | minijinja 3.1.0 | Apache-2.0 |
| images | fast_image_resize 6.2.0, rapid-qoi 0.6.3 | MIT OR Apache-2.0 |
| hashing | blake3 1.8.9 | CC0-1.0 OR Apache-2.0 |

The Benchmarks Game's fastest Rust entries belong here too. They are under a
revised BSD licence. A copied entry keeps its author line, the copyright
notice, the conditions and the disclaimer, and the game's name is not used to
promote Aura.

The Aura version only needs the part the workload uses. The README of each
port says what it leaves out, and the workload must not make Rust pay for a
feature that Aura lacks.

## Large Applications

An SQL database with a write-ahead log, a web service with sessions and
storage, a compiler for a small language, a game simulation, a columnar data
pipeline, a full-text search engine, a JavaScript-like interpreter, a
version-control store, a document layout engine, and a message broker.

Each is written in Aura and in ordinary Rust from one specification, by
different sessions, so neither is a translation of the other. An expert pass
over the Rust version follows.

## Measurement

- Versions run in rotation, after one unrecorded turn each.
- One-thread programs are pinned to one CPU on Linux.
- The interval resamples programs as well as runs, because the claim is about
  programs outside the suite.
- Peak memory, response times and binary size are recorded. The bar covers
  speed only, and a published result shows the rest beside it.
- `small` and `large` sizes, one worker against many, and `--target-cpu`
  levels are published next to the headline.

## Open

- Four Aura programs split parallel work into four parts, because a program
  cannot ask how many CPUs there are. rayon uses all of them. Settle this
  before measuring on a machine with more than four.
- Startup and build time are still measured by the older scripts.
- Two reasons to skip a crate, `no_job` and `outside`, need judgement. The
  written reason is public, so a reader can dispute it.
- Machines: an AMD host and a quiet Apple host are needed for the claim.
