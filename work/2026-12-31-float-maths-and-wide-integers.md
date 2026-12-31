# Float Maths, 128-Bit Integers and Proving Float Loops

31 December 2026. The Rust comparison suite listed causes of slow programs and
slow builds. This work fixes four of them for every program.

## What Changed

- `math` functions, `**` and `numbers.Complex` pass plain numbers to the runtime
  ([ADR-0409](../architecture_docs/decisions/0409-float-maths-in-words.md)).
- `int128` and `uint128` live in two registers
  ([ADR-0410](../architecture_docs/decisions/0410-hosted-wide-integers.md)).
- A check is asked only about the floats it reads
  ([ADR-0411](../architecture_docs/decisions/0411-checks-without-unread-floats.md)).
- A loop reads a compiled constant once
  ([checkpoint 124](../architecture_docs/124-float-maths-and-wide-integers-checkpoint.md)).

## How It Was Checked

- 16 `uint128` and 19 `int128` edge values went through every operator, cast,
  rotation and `min`, `max` and `abs`. The new native code, the old native code
  and the interpreter printed the same 11,853 lines, 2,232 of them failures
  with their message, place and frames.
- Two programs keep 128-bit integers in lists, dictionaries, classes, enums,
  closures, generators, trait objects, queues and tasks. They found one bug, in
  a task's arguments, which is fixed. They are now run-pass fixtures.
- The runtime entries for `math` are compared bit for bit with the boxed
  functions.
- All 276 verified programs in the book and manual prove as many checks as
  before, with Z3 5.3.3.

## Already Fixed Before This Work

- The memory leak of `.abs()` on a `Complex` in a `mut` loop does not happen on
  this base. Eight programs that rebind other values in a loop (copy classes,
  classes, enums, tuples, `str`, unions, 128-bit integers and `Complex`) stay
  at 4 MB with 300,000 and with 3,000,000 rounds.
- `[value] * n` has the right type and fills the list directly.

## Left Open

- Wrapping and saturating methods of the 128-bit types use boxes.
- A tuple held in a local is a box, so `PAIR[1]` in a loop takes about 40 ns.

## Follow-Up: Row Lengths

- A loop that writes `a[i][j]` now keeps the lengths of the rows (ADR-0416).
- Elimination with row swaps, with contracts that state the row length, proves 29
  of 29 checks. The version without contracts goes from 7 to 14 of 22.
- Without its bounds checks, elimination of a 900 by 900 matrix takes 0.62 s in
  place of 0.75 s. Bounds checks are not the main cost of `lu_solve`.
- `lu_solve` of the Rust suite states no row length, so its inner loop keeps its
  checks. Its proofs take 28 s in place of 69 s.

## Follow-Up: Rows Of Nested Lists

- Cause of the slow `lu_solve`: each pass of the inner loop found both rows again,
  and the loop was not vectorized (ADR-0419).
- Suite, medium size, one machine: `lu_solve` 3,760 ms before, 417 ms after, ordinary
  Rust 387 ms, expert Rust 95 ms. `rayon_life` 104 ms before, 80 ms after (small size).
- A loop over two row views of 1,000 elements, 300 million passes: 0.14 s. Before, 3
  million passes took 1.6 s, because each read copied the row.
- A row passed to a function that changes it now stays in its list for the call: a
  test of `axpy(a[i], b, m)` took 0.52 s before and 0.055 s after (flat list 0.050 s).
- Rows in a field, `self.rows[i][j]`, are found once too: a test of matrix methods took
  0.50 s before and 0.059 s after.
- A loop that also writes a scalar field, `self.total += self.rows[i][j]`, has a copy
  too: 0.17 s before, 0.07 s after. When it also changes the row: 0.63 s, then 0.07 s.
- Open: `add_scaled(a[1], a[1].copy(), 1)`, with a `mut` first parameter, passes `aura
  check` and then fails to build with AU2999 (invalid MIR loan). Older than this work.

## Follow-Up: Wrapping And Saturating 128-Bit Methods

- They use the two-word arithmetic of ADR-0410 instead of boxes. Two million steps of
  `integer_wide_products` took 0.36 s before and 0.02 s after.
- About 18,000 results on edge values equal the interpreter's. A shift count out of
  range stops with the same report.

## Follow-Up: SIMD Lanes

ADR-0420. Time for 256 numbers through a dot product, in ns:

| Class | Before | After |
| --- | --- | --- |
| `F32x8` | 255 | 35 |
| `F32x8`, a store | 432 | 24 |

- After the change `F32x4` takes 39 ns, `F64x2` 61, `F64x4` 44, `I64x2` 135, and
  `I64x4` 154.
- A dot product over a list in a field took about 13 times as long as Rust before, and
  about 3 times after.
- Checked against the interpreter for all six classes: loads and stores out of range,
  at negative and very large indexes, on shared, nested, field and growing lists, and
  with steps of 1, 2, 3, 6 and 8. For the float classes also NaN, infinities, signed
  zeros and the smallest numbers.
- Open: integer lanes check each sum for overflow, one lane at a time.
