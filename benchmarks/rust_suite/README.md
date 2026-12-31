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
