# ADR-0376: Aura writes Metal kernels for language models

Status: Accepted.

## Context

The Metal device handed every expression to MPSGraph. That library has no
paged cache, no packed matrices and no `bfloat16` before macOS 14, and it
waits for each graph. The steps of a language model ran on the CPU.

## Decision

- The generator that writes CUDA kernels also writes Metal ones. A `Target`
  chooses the words that differ, and macros cover the rest, so the kernels
  of elementwise work, reductions and paged attention have one text.
- Products and picks of tokens have Metal kernels of their own.
- A plan runs as kernels when it has a 16-bit float, a packed matrix, a paged
  cache, a pick of tokens, or a slice or selection of integers. Other plans,
  such as training steps, stay on MPSGraph.
- The kernels need an M1 or a later chip and macOS 14. Other Macs run these plans on the
  CPU, and so does a plan that needs more than 31 buffers in one kernel.
- `AURA_TENSOR_METAL_KERNELS=0` turns the kernels off, and `all` runs every
  plan on them, whatever the chip. Both are for measuring and testing.

## Consequences

- A new operation of the generator works on both GPUs.
- Metal has no 64-bit floats, so `sample` computes its chances in integers.
  It picks the tokens the CPU device picks.
- The kernels are compiled by the system when a program first needs them.
  macOS keeps compiled kernels between runs.
