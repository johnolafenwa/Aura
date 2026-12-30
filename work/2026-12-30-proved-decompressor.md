# Proved Decompressor

## Goal

A gzip and zip decompressor in Aura, proved at `strict` never to crash or read
out of bounds, and fast enough to stand beside zlib.

## Work Completed

- `examples/packages/inflate` with tests, and `examples/packages/inflate_check`,
  which compares it with the library's `gzip`.
- The `gunzip` cross-language program. A program may now be a package.
- Proved checks go in imported modules and on scalar list writes, and erased
  checks get the full limit. ADR-0342.
- Module constants, `extend`, `xs + ys` and `[x] * n` in the verifier.
  ADR-0343.
- Compiler fixes: `counts = [0] * 16` then `counts[i] += 1` crashed the
  compiler; an imported module that reads a `from`-imported constant crashed
  it; literals chosen by a conditional, and constant expressions such as
  `(1 << 8)`, did not take the type of the integer beside them.
- [Checkpoint 105](../architecture_docs/105-proved-decompressor-design-checkpoint.md)
  and the manual page.

## Verification

- `aura verify --strict`: 885 of 885 checks in 63 functions, none trusted.
- 300,000 seeded inputs agree with the library's `gzip` (seeds 12, 13, 14).
- 11 files of the Snappy test set at levels 0 to 9 and four other strategies:
  all 154 decode to the original bytes.
- `gunzip`: 311 ms Python, 209 ms Rust, 259 ms Aura.
- Seven other cross-language programs run as many instructions as on main.

## Findings Not Fixed

- `xs + []` passes `aura check` and then fails to build with `AU2002` and to
  run with `AU4001`, because the empty literal has no element type of its own.
- A loop that passes its list to a call loses the fast list form described in
  checkpoint 105, so the core repeats a few lines instead of calling a helper.

## Follow-Up

- A specification of DEFLATE, to prove the output too.
