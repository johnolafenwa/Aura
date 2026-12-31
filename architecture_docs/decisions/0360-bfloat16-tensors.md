# ADR-0360: `bfloat16` is a second 16-bit tensor dtype

Status: Accepted.

## Context

The open language models are published in `bfloat16`. Aura could read such a
file only as `float32`, which doubles the memory each token has to read, or
as `float16`, which overflows past 65,504. For one request the speed of a
model is the speed at which the GPU reads its weights, so the weights have to
stay in 16 bits.

## Decision

- `tensor.bfloat16` names the dtype of a `Tensor[bfloat16]`, like
  `tensor.float16`. There is no `bfloat16` number or array: a tensor takes
  and gives `float32` ones, and each element is the nearest `bfloat16`, ties
  to even.
- The runtime has one type for both, `Narrow::Half` and `Narrow::Brain`. In
  host memory either is a `float32` array whose elements are rounded after
  each operation, so the CPU device stays the reference.
- On CUDA an element is 16 bits. The generated kernels compute in `float32`
  through a small struct, `aura_b`, and matrix products use cuBLAS with
  `bfloat16` operands and `float32` arithmetic.
- `float16`, `bfloat16` and `float32` do not mix in one operation. A program
  converts with `to_float16()`, `to_bfloat16()` or `to_float32()`.
- `load_bfloat16` reads a safetensors tensor and `save` writes `BF16`.
- Metal keeps a `bfloat16` tensor in host memory, as it does a `float16` one.

## Consequences

- A dtype that a GPU stores in 16 bits is a new arm of `Narrow`, not another
  flag on a tensor.
- Host memory holds four bytes for each element, so a program loads a large
  model to the device one tensor at a time.

Completion: the bfloat16 tests in `tensor_half_tests.rs` (rounding of every
bit pattern, generated kernels against the CPU device, saved files), and
`bfloat16_tensors_take_and_give_float32_numbers`.
