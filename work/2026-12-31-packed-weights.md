# 4-bit and 8-bit Weights

The tensor module multiplies by matrices of 4 to 8 bits an element and reads
them from GGUF files. Design:
[checkpoint 114](../architecture_docs/114-packed-weights-design-checkpoint.md).

## Result

- Five formats: `q4_0`, `q8_0`, `q4_k`, `q5_k`, `q6_k`.
- `Qwen3-0.6B-Q8_0.gguf`, 639 MB: all 197 packed matrices load in 0.7 s on a
  shared 4-core Linux container. Four tensors compared with llama.cpp's Python
  package, the 151,936 by 1,024 embedding among them, are equal bit for bit.
- The kernels compile with NVRTC 12.9 and give the CPU device's results when
  compiled for the CPU.

## Not Measured Yet

Nothing here has run on a GPU. `benchmarks/tensor/packed.au` is the program
for that.

## Found on the Way

A generic method of an imported class whose result was used inside a longer
expression failed with `AU4001`, because lowering did not take the method's
own type parameters from its arguments. Fixed in `mir.rs`, with
`packed_matrices_multiply_and_load_from_gguf_files` as the test.
