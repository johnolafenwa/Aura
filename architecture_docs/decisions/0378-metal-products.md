# ADR-0378: Matrix products on Apple GPUs

Status: Accepted.

## Context

One token reads every weight once, so its speed is that of the memory. Many
tokens are limited by arithmetic, which Apple GPUs do fastest on matrices of
8 by 8.

## Decision

- Up to three rows use a kernel that reads each line of the matrix once.
  `AURA_TENSOR_METAL_FEW` changes the number.
- More rows use a kernel of 8 by 8 tiles.
- Both kernels decode a packed matrix as they read it. The matrix is never
  written out, so a product with many tokens keeps its exact elements.
- A SIMD group of 32 threads takes four lines.
  `AURA_TENSOR_METAL_DENSE_LINES` and `AURA_TENSOR_METAL_PACKED_LINES` change
  that to 1, 2 or 8.
- Terms are added in `float32`.

## Consequences

- The three numbers are first choices. `benchmarks/engine/compare_mac.sh`
  measures them.
