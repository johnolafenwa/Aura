# ADR-0381: Three groups of programs, and 100 fresh ones

Status: Accepted. Changes the counts of
[ADR-0380](0380-rust-comparison-suite.md) and its rule about pull requests.

## Context

The suite had 70 programs, and Aura is tuned on all of them. They are general
programs, and Aura is meant for ML systems first. In the first results a
program could be hundreds of times slower than Rust for one reason, such as a
list inside an object, and a median hides that.

## Decision

- **Feature tests**, 200: small programs that combine language features. They
  are for finding slow cases, and never count towards a claim.
- **Known real programs**, 200, 20 of them large applications. Tuning on them
  is allowed.
- **Fresh programs**, 100 for each release that makes a claim, in place of 30.
  The claim comes only from these.
- Half of the known and of the fresh programs are ML systems. The fresh ones
  come from ten crates.io keywords, as the general ones come from ten
  categories. The keywords were chosen before any fresh program was measured.
- ML programs are also compared with the tool people use for the job. GPU
  programs are reported apart.
- Results are published as a score for each area, with the slowest 10%,
  memory and response times.
- A sample of about ten programs runs on each change. It checks the output and
  fails only when a program got much slower against Rust. All known programs
  and feature tests run on a schedule. No run on a shared machine supports a
  claim.

## The bar under both versions

The bar got stricter: 100 fresh programs for 30, 180 known ones for 100, 20
large applications for 10, and a new rule that the ML and the general half each
have a median below 1.0. No threshold got looser. No fresh program had been
measured. Under both bars the answer on this day is the same: not
enough evidence. On the 70 known programs 0.19.0 takes a median of 10.7 times
ordinary Rust's time, which would fail both.

## Consequences

- A release that makes the claim needs 100 new programs, by authors who have
  not worked on Aura's speed.
- Fewer people do ML in Rust than in Python, so some of the drawn ML crates
  will be little known. The known ML programs cover the popular tools.
- About two thirds of the known programs are still to be written when this is
  accepted. Until then the bar reports what is missing.

Completion: `scripts/test_bench_rust_suite.py` and
`scripts/test_draw_rust_suite.py`.
