# Faster `float32` Matrix Products

## Goal

Bring `Array[float32].matmul` level with the CPU library PyTorch uses, for
the 0.20 inference engine.

## Work Completed

- Kernels for AVX-512, AVX2, NEON and SSE2 with one rounding per step.
  [ADR-0370](../architecture_docs/decisions/0370-fused-float32-matmul.md)
- Helper threads that stay between products, and splits that also cover a
  single row.
  [ADR-0371](../architecture_docs/decisions/0371-float32-matmul-kernels-and-threads.md)
- [Checkpoint 113](../architecture_docs/113-float32-products-design-checkpoint.md),
  the manual, the changelog, and `benchmarks/simd/float32_products.au`.

## Verification

- Every kernel against a plain `f32::mul_add` loop, bit for bit, on 1, 3 and
  16 threads. The NEON kernels ran in an emulator.
- The step without FMA against `f32::mul_add` on special values and 300,000
  others.
- Times are in [the benchmark's page](../benchmarks/simd/README.md).

## Follow-up

- Time the NEON kernels on an Apple machine.
