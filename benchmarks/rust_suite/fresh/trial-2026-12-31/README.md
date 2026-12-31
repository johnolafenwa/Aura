# Fresh trial, 31 December 2026

Ten programs, written once and measured once, to answer one question: do the
0.20 speed fixes help programs nobody tuned for as much as they helped the
public suite? On that suite's 70 programs the median went from 10.6 times
ordinary Rust's time on 0.19.0 to 3.1 times on commit `9ac04050c`.

The results are in [RESULTS.md](RESULTS.md). This is a trial, not evidence for the claim in the suite's `bar.json`.

## Rule, committed before the draw

1. **Pool.** [pool.json](pool.json) lists 17 areas with four jobs each: nine
   machine learning areas and eight general ones. The writer made the list. No
   job repeats a program in `benchmarks/cross_language` or the public suite.
2. **Draw.** The seed is the full hash of the commit being measured, which
   existed before the pool. Names are ordered by the SHA-256 of `<seed>/<name>`.
   The first five areas of each half are used, and the first job in each.
   `python3 draw.py` repeats it. Nothing is redrawn because Aura is slow at it
   or cannot build it.
3. **Specify.** [SPEC.md](SPEC.md) says what each program does, and is committed
   before any program is written.
4. **Write.** Each program has an Aura and an ordinary Rust version that use
   the same method and the same kinds of data structure, each in its language's
   usual style with its standard library. Only output is checked.
5. **Size.** The size comes from the Rust version alone, at about 100 to 300 ms.
6. **Freeze.** All programs and sizes are committed before the first Aura
   timing. After that a program changes only to correct a wrong answer.
7. **Measure.** Both compilers in one session on one machine, in turns.
   Every result is published, including failures and timeouts.

The release rule draws crates using a public random number. Cloud sessions
cannot fetch that number or crates.io's lists, so this trial uses the pool and
seed above instead.

## What the writer knew

The writer had not worked on Aura's speed and did not read the fixes, their
notes or the findings files before the freeze. The writer had seen one-line
titles of the fix work in the project index (for example tuples, enums,
nested objects, sorting, dictionaries), and the public suite's 0.19.0 table.
The pool names jobs, not language features, to keep that from steering it.

## After the trial

The programs now belong to the known programs, in `benchmarks/rust_suite/programs`,
with an expert Rust version of each. Some have a larger `medium` size than here,
so that expert Rust runs long enough to time. They no longer say anything about code
that Aura was not tuned for.
