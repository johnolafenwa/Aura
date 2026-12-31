# ADR-0371: `float32` products run in packed tiles on threads that stay

- Status: Accepted
- Date: 2026-12-31
- Builds on: ADR-0370, ADR-0085
- Amends: ADR-0093, for `float32` products

## Context

ADR-0093 computes two rows by 32 `float32` columns at a time with 256-bit
registers, reads the left operand where it lies, and starts new threads for
each product above two million multiply-adds. Only rows are shared, so one
token times a weight matrix ran on one thread. arm64 had no tiles.

## Decision

- **One set of generic kernels, one compiled copy for each instruction
  set.** A tile is 14 rows by 32 columns with AVX-512, 6 by 16 with AVX2,
  12 by 8 with NEON, and 4 by 8 with SSE2. The CPU is asked at run time.
- **Three loops.** Most products pack blocks of both operands and run
  tiles. A product of fewer than 24 rows adds scaled rows of the right
  operand directly, because packing it would cost as much as the product. A
  matrix times a vector turns the matrix, so many rows advance in one
  register.
- **Threads split the longer side of a packed product**, and each packs what
  it needs. Handing packed panels from core to core cost more than packing
  some of them twice. A product of few rows splits its rows and then its
  columns, so a single row uses every thread.
- **Helper threads stay between products.** They look for work for 40
  microseconds, then sleep. A product uses one more thread for each 2^18
  multiply-adds.
- **A product under 2^22 multiply-adds does not wake sleeping helpers**,
  unless it starts within 40 microseconds of the last one. Waking them takes
  about as long as such a product. A 128 by 128 product on four cores ran at
  twice the speed of one core with the helpers awake, and slower than one
  core when it had to wake them.
- **One product uses the helpers at a time.** Another product that starts
  meanwhile runs on its own thread. The calling thread takes tasks itself
  and waits only for helpers that have taken one, so it never waits for a
  thread that is not running.
- **`AURA_ARRAY_THREADS` keeps its meaning.** `AURA_ARRAY_KERNELS=avx2`
  passes over AVX-512, and `baseline` over both.

## Alternatives rejected

- **MKL, OpenBLAS or Accelerate.** Each gives its own digits, adds a large
  dependency, and changes its digits with the thread count or the CPU.
- **The matrix registers of Apple CPUs and AMX on Intel.** Apple reaches
  them only through Accelerate. Intel's take `bfloat16`, not `float32`.
- **A new thread for each product.** Starting one takes as long as a
  product of 128 by 128.
- **The task scheduler's workers.** As in ADR-0093, the kernel must not
  yield, and a product can run before any task exists.

## Consequences

- A process that multiplies large `float32` matrices keeps up to 15 idle
  threads, and up to about 2 MiB of buffer for each thread that multiplied.
- Tasks that multiply at the same time no longer start more threads than
  the machine has.
- `float64` products keep ADR-0093's kernels and threads.
