# Second fresh check, 31 December 2026

Ten new programs, written once and measured once on each of three compilers:
the released 0.19.0, the first round of 0.20 speed fixes (`9ac04050c`) and the
second round. The question is how much the second round helps programs nobody
tuned for. On the public suite's 70 programs the median went from 10.6 times
ordinary Rust's time to 3.1 and then to 2.4.

The results are in [RESULTS.md](RESULTS.md). It repeats the method of the first trial (`fresh/trial-2026-12-31`), so that
the two can be compared. It is not evidence for the claim in `bar.json`.

## Rule, committed before the draw

1. **Pool.** [pool.json](pool.json) has the first trial's 17 areas with four
   jobs each. Jobs drawn then, and jobs that are now in the public suite, its
   feature tests or `benchmarks/cross_language`, were replaced.
2. **Draw.** The seed is the full hash of the tip of `main` when this work
   started, which existed before the pool. (The first trial used the hash of
   the commit it measured. The second round's commit is only asked for after
   the programs are frozen.) Names are ordered by the SHA-256 of
   `<seed>/<name>`. The first five areas of each half are used, and the first
   job in each. `python3 draw.py` repeats it. Nothing is redrawn because Aura
   is slow at it or cannot build it.
3. **Specify.** SPEC.md says what each program does, and is committed before
   any program is written.
4. **Write.** Each program has an Aura and an ordinary Rust version that use
   the same method and the same kinds of data structure, each in its language's
   usual style with its standard library. Only output is checked.
5. **Size.** The size comes from the Rust version alone, at about 100 to 300 ms.
6. **Freeze.** All programs and sizes are committed before the first Aura
   timing. After that a program changes only to correct a wrong answer.
7. **Measure.** All three compilers in one session on one machine, in turns.
   Every result is published, including failures and timeouts.

## What the writer knew

The writer has not worked on Aura's speed and did not open the fixes, their
notes, the findings files or the first trial's results before the freeze. Some
of it was seen all the same, before the pool was written. The project index
gives one-line titles of the fix work. A summary of the first trial was also
shown to the writer automatically: its medians, and that boosted trees
(reading a list of lists held in an object), a spelling corrector and a
quadtree were its slow programs. The names of the suite's programs and feature
tests were read, to avoid repeats. The pool names jobs, not language features,
and the draw picks among them, to keep that from steering the choice.

## Before the freeze

The output of every program was compared with Rust's at a small size, with
programs built by 0.19.0. No time of an Aura program was taken. One program
changed: `base32_with_checksum` joined three lists with `+`, which stops with
`AU4001` in 0.19.0, and now uses `extend`, as the Rust version does.
