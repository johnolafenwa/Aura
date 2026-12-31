# ADR-0374: Products with a packed matrix keep the tokens as floats

Status: Accepted.

## Context

llama.cpp rounds each token's elements to 8 bits and multiplies integers.
That loses precision once more in every layer. A GPU multiplies floats as
fast as integers, and one request is limited by memory and not by
arithmetic.

## Decision

- On CUDA the tokens stay `float32`, `float16` or `bfloat16`, and the terms
  of a product are added in `float32`.
- One warp multiplies a few rows by a few tokens. Its threads read
  neighbouring groups of 32 elements. Warps that share rows are in one block.
- A code becomes a float by putting its bits in the fraction of `1.0`. The
  sum is corrected once for each group with the sum of the token's elements.
- From 64 tokens the kernel writes the matrix out in the tokens' dtype and
  cuBLAS multiplies. Its products are many times faster than a kernel's, and
  writing the matrix once is then cheap. `AURA_TENSOR_UNPACK_FROM` changes
  the number, and `0` turns this off. `AURA_TENSOR_PACKED_TILE`, such as
  `4x8`, sets the rows and tokens of one warp. Both are for measuring.

## Consequences

- A long prompt sees the matrix rounded to the tokens' dtype. In `bfloat16`
  that is about the precision of an 8-bit weight. In `float32` it is exact.
- The kernels are checked on the CPU against the CPU device, and with
  NVIDIA's compiler by `scripts/check_cuda_kernels.py`.
