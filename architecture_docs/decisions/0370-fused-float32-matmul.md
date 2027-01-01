# ADR-0370: A `float32` `matmul` rounds each step once

- Status: Accepted
- Date: 2026-12-31
- Amends: ADR-0086 and ADR-0093, for `float32` products

## Context

ADR-0086 rounds each product of a `matmul` before adding it, which gives the
digits of the plain three-loop program. ADR-0093 kept that rule and rejected
fused multiply-add, whose one instruction multiplies, adds and rounds once.
Its 256-bit prototype gained 1.25 to 1.35 times, and a CPU without the
instruction would have given other digits.

The inference engine of 0.20 changes the balance. Nearly all of its CPU time
is `float32` matrix products. With 512-bit registers and larger tiles, a
prototype did 166 billion operations a second on one core fused, and 91
billion with two roundings. MKL, the library PyTorch calls, did 182.

## Decision

- **A `float32` `matmul` computes `sum = fused(sum + a * b)`.** Each result
  element starts at zero and takes its products in ascending order of the
  inner index, as before. Each step rounds the exact value of
  `sum + a * b` once to `float32`.
- **Every operand shape follows the rule**, vectors and batches included.
- **The result is the same on every CPU and any number of threads.** The
  rule names one result. AVX-512, AVX2 with FMA, and NEON have the
  instruction. An x86-64 CPU without it computes the same step from
  `float64` operations. The product of two `float32` values is exact there.
  The sum is right after rounding to `float32` unless it lies halfway
  between two values or is too small to be normal. Those cases round the
  `float64` sum to odd first.
- **`float64` and integer products do not change.** Neither do `dot`,
  `sum`, and the elementwise operators.
- **The verifier is not affected.** It knows only the shape of a `matmul`.
  The interpreter and compiled programs call the same kernel.

## Alternatives rejected

- **Keep two roundings.** Half the speed of the libraries the engine is
  measured against.
- **A separate `fast_matmul`.** The two results are equally accurate or
  better with one rounding, so a program has no reason to choose the slow
  one. `Tensor` layers would all have to call the other name.
- **Fuse only where the CPU can.** Two machines would print different
  digits.
- **Reorder the additions too.** The tiles already keep every register
  busy in the stated order.

## Consequences

- The last digits of a `float32` product can differ from 0.19 and from a
  loop that multiplies and adds in Aura.
- An x86-64 CPU without FMA is about ten times slower at `float32` products
  than before. Intel and AMD have shipped FMA in their main lines since
  2013. `AURA_ARRAY_KERNELS=baseline` selects the same slow kernels.
