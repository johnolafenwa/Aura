# Language Models on Apple GPUs

Design:
[checkpoint 122](../architecture_docs/122-metal-kernels-design-checkpoint.md).

## Result

- Metal kernels for 16-bit floats, packed matrices of all five formats, the
  paged cache and attention, `sample` and integer selections.
- Steps start without waiting, and the cache is written in place.
- Every kernel gives the CPU device's results when compiled for the CPU.
- On a hosted Mac's virtual M1 the 125 tensor tests pass on the GPU, and
  Apple's compiler takes all 344 kernel programs of the tests.
- Qwen3-0.6B Q4_K_M runs there with every step on the GPU. Of 72 tokens, 71
  are the first choice of `transformers` with the same file in `float32`, and
  the other is 0.12 behind it. The CPU device gives 70 of 72.
- A `Replay` step works there too. Preparing a step of that model for one text
  of 512 tokens took 11 ms before and 2 to 4 ms after, over 64 steps.

## Found on the Way

- The compiler of Metal 3.0 dropped a shift from a `bfloat16` rounding written
  on integers.
- A number made inside a step went to a new buffer on Metal, so no two steps
  looked the same and none was replayed. One number now stays in host memory.
- Metal's plain `tanh` and `cos` are the fast ones even with safe math.

## Not Measured Yet

The speed on a real Mac, and against llama.cpp. `benchmarks/engine/compare_mac.sh`
measures both in one session.
