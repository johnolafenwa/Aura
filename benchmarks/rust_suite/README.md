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
  they would normally pick.
- **Expert Rust** is the fastest version we can find. It comes from a
  well-known project or its performance guide where one exists.

Both use Rust's release build with `lto = "fat"` and one codegen unit.
Overflow checks are off, as they are by default. The Aura version is ordinary
Aura built with plain `aura build`.

"Faster than ordinary Rust" and "faster than expert Rust" are separate
claims. A result for one is never quoted for the other.

## The bar

[bar.json](bar.json) was fixed on 31 December 2026, before the first timing.
A claim is met only when all of this holds, on Intel, AMD and Apple chips, in
two runs on different days:

- on the hidden programs, Aura's median time is at most 0.90 of Rust's
- the 95% interval of that median stays below 1.0
- no program, public or hidden, takes more than 1.5 times Rust's time
- Aura wins more than half of the categories
- the suite has 100 public programs, 10 of them large applications, 30 hidden
  programs and 8 categories

With anything missing, the answer is "not enough evidence".

## Running

```sh
cargo build --release -p aura
python3 scripts/bench-rust-suite.py --check
python3 scripts/bench-rust-suite.py --report intel-public.json
python3 scripts/bench-rust-suite.py --suite ../hidden --redact --report intel-hidden.json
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
| `csv_report` | text | the `csv` crate, reusing one byte record |
| `hash_join` | collections | `hashbrown` with its fast default hash |

## First results

Aura 0.19.0 loses both, measured on 31 December 2026 on one Intel Linux
container with 11 runs each at the `medium` size. Times are medians in
milliseconds.

| Program | Aura | Ordinary Rust | Expert Rust | Aura / ordinary | Aura / expert |
| --- | ---: | ---: | ---: | ---: | ---: |
| `csv_report` | 1,272 | 120 | 83 | 10.64x | 15.25x |
| `hash_join` | 3,663 | 203 | 90 | 18.08x | 40.94x |

Aura's peak memory was 342 MiB against 20 MiB on `csv_report`, where
`csv.parse` returns every row at once, and 58 MiB against 15 MiB on
`hash_join`.

The [work note](../../work/2026-12-31-rust-comparison-suite.md) says where the
time goes. These programs stay as they are.
