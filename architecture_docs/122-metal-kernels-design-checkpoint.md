# Metal Kernels

How language models run on Apple GPUs.
[ADR-0376](decisions/0376-metal-kernels.md) covers which plans use the
kernels, [ADR-0377](decisions/0377-metal-timeline.md) how they start and
[ADR-0378](decisions/0378-metal-products.md) the products.

## Parts

| File | Holds |
| --- | --- |
| `tensor_codegen.rs`, `tensor_paged_codegen.rs` | the text both GPUs share |
| `tensor_metal_codegen.rs` | the macros for Metal, the products, `sample`, the names |
| `tensor_metal_helpers.metal` | the functions the kernels call |
| `tensor_metal_run.rs` | compiling, starting and waiting |
| `metal_shim.m` | the calls to Metal |
| `tensor_metal_tests.rs`, `tensor_metal_harness.h` | the tests |

## Kernels

- A kernel runs in groups of 256 threads, which are 8 SIMD groups of 32.
- A kernel's name is the SHA-256 of its text, with the numbers of its
  buffers left out. The layers of a model have equal kernels, so a model of
  36 layers compiles those of one.
- The actions of a plan are ordered in waves. Those of one wave do not wait
  for each other.
- A kernel takes at most 31 buffers.
- The kernels name Metal's `precise::` functions. The plain names are the fast
  ones even with safe math, and the fast `tanh` of a large number is a NaN.
- `bfloat16` rounding is Metal 3.1's own. The compiler of Metal 3.0 dropped the
  shift from a rounding written on integers.

## Checks

- On Linux the Metal text is compiled as C++. The harness runs the threads of
  a group as coroutines, so barriers and SIMD sums do what they do on a GPU.
  Every test that runs a plan's CUDA kernels runs its Metal kernels too.
- On a Mac the same tests run on the GPU, also on the virtual one of a hosted
  Mac.
- `AURA_TEST_KERNEL_SOURCES=<dir>` keeps each source, which `xcrun metal`
  compiles.
- `AURA_TENSOR_TRACE=1` prints the GPU time of each kind of kernel.
- `benchmarks/engine/compare_mac.sh` runs the tests, the timings and
  llama.cpp on one Mac.

## Known Gaps

- A float matrix is multiplied in `float32` tiles. `half` tiles may be faster.
- One program uses one GPU, and no kernel uses the neural engine.
