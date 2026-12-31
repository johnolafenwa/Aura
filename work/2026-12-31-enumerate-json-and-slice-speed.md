# Loops With Positions, JSON Into Classes, and Slices as Arguments

The Rust comparison suite found three general causes of slowness that
[ADR-0406](../architecture_docs/decisions/0406-lockstep-loops-bind-targets-directly.md),
[ADR-0407](../architecture_docs/decisions/0407-derived-codecs-read-a-document-in-one-pass.md)
and [ADR-0408](../architecture_docs/decisions/0408-span-bounds-are-worked-out-in-place.md)
remove. The work starts from the 0.20 speed branch (pull request 471) at
`aacf2083b`. "Before" below is that commit.

## Small Programs

Nanoseconds per element, on a four-CPU Intel cloud machine:

| Loop | Before | After |
| --- | ---: | ---: |
| `enumerate(list[int64])` | 290 | 1.1 |
| `enumerate(list[float32])` | 391 | 0.7 |
| `zip(list[int64], list[int64])` | 359 | 1.1 |
| `enumerate(Span[int64])` | 293 | 1.4 |
| `enumerate(list[str])` | 307 | 5.4 |
| `enumerate` over a small class | 848 | 1.4 |
| `enumerate(list[list[int64]])` | 679 | 1.8 |
| `enumerate` over a list of tuples | 1,029 | 171 |

- Reading 10,000 messages of 20 items into classes: 0.66 to 0.89 s before,
  0.07 s after.
- 3,000,000 calls that take a slice: 1.43 s before, about 0.4 s after. The
  same calls with a list and a position take 0.4 to 0.5 s.

`reversed` was already fast.

## Suite Programs

Medium size, three runs each, programs unchanged. Milliseconds, and the ratio
to ordinary Rust from the same run:

| Program | Before | After | Ratio before | Ratio after |
| --- | ---: | ---: | ---: | ---: |
| `json_typed` | 4,577 | 576 | 59x | 7.5x |
| `json_points` | 3,076 | 1,046 | 34x | 12x |
| `grep_literal` | 1,953 | 279 | 11x | 1.7x |
| `grep_regex` | 1,360 | 315 | 6.7x | 1.5x |
| `grep_tree` | 2,314 | 1,137 | 14x | 7.5x |
| `markdown_html` | 858 | 288 | 12x | 2.9x |
| `table_join` | 2,272 | 1,370 | 11x | 7.2x |
| `json_value` | 179 | 177 | 1.7x | 1.7x |

`image_resize` with two turns takes 3.1 s against 15.7 s. One run each.

These are three-run timings on a shared machine, so differences below about
ten percent mean nothing.

## With the Combined Speed Branch

Merged with the tuple, dict, nested object and generator work, `json_points`
takes 270 ms, 2.4 times ordinary Rust, because its points are no longer
boxed. `table_join` takes 1,102 ms and `json_typed` 485 ms.

A fifth of what was left in `json_points` tested whether each decimal is a
whole number. The JSON parser now adds up the digits of a number while it
scans them. That settles whole numbers of up to 18 digits, and decimals
whose digits an `f64` holds exactly. Other numbers are read as before.
`json_points` runs 37% fewer instructions for it (224 million against 356
million for 60 documents), and took about a quarter less time in five
paired runs on a busy machine.

## What Is Left

- `json_typed` spends its time in many small places: the parse about 21%,
  the parts about 18%, and building the objects about 27%. Taking each text
  from its list goes through a general runtime call, about 9%.
- `in`, `index` and `count` on a span make a runtime call and copy the
  elements of an unboxed list first.
- `[7, 20] + [3] * 20` passes `aura check` and then fails in `aura run` and
  `aura build` with AU4001. The speed branch has this defect too. It is not
  fixed here.

## Checks

- `json_codec_direct_parts` and `lockstep_loop_forms` are new fixtures. Their
  output is the same from the compiler before the change, the interpreter and
  a compiled program.
- Every other `json_codec_*` and span fixture gives the same output from the
  same three.
- `json_typed_parts_tests.rs` covers each shape and malformed shape text.
- `aura verify --strict` proves every function of a small program with a
  derived codec, and lists no trusted one.
