# Packed Weights

Matrices of 4 to 8 bits an element, read from GGUF files.
[ADR-0372](decisions/0372-packed-weights.md) covers the format in memory,
[ADR-0373](decisions/0373-gguf-files.md) the files,
[ADR-0374](decisions/0374-packed-products.md) the kernels and
[ADR-0375](decisions/0375-packed-tensor-type.md) the Aura type.

## Parts

| File | Holds |
| --- | --- |
| `tensor_gguf.rs` | the GGUF parser and the loaders |
| `tensor_quant.rs` | the formats, the reordering, the CPU operations, `pack` |
| `tensor_quant_codegen.rs` | the CUDA kernels |
| `tensor_quant_tests.rs` | the tests |

## The Words of a Matrix

| Part | `q4_0` | `q8_0` | `q4_k` | `q5_k` | `q6_k` |
| --- | --- | --- | --- | --- | --- |
| low bits of the codes | 4 | 8 | 4 | 4 | 4 |
| high bits | none | none | none | 1 | 2 |
| scales | in the steps | in the steps | 6 and 6 bits a group | 6 and 6 bits a group | 8 bits for 16 elements |
| steps | a half a group | a half a group | with the scales | with the scales | a half a block |

A group is 32 elements and a block is 256. `Layout::starts` gives where each
part begins, and the kernels take those numbers as template arguments.

## Checks

- The decoded elements of each format, and the blocks `pack` writes, equal
  those of llama.cpp's Python package, by checksum over pseudorandom blocks.
- Damaged files: cut at many lengths, wrong counts, shapes that overflow,
  names used twice.
- Every generated kernel, compiled for the CPU, against the CPU device: each
  format, three dtypes, 1 to 70 tokens.
- With an NVIDIA GPU, the same expressions on the GPU.

## Gaps Left

- Metal runs packed products in host memory.
- `q2_k`, `q3_k` and the `iq` formats are not read.
