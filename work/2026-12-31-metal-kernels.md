# Language Models on Apple GPUs

Design:
[checkpoint 122](../architecture_docs/122-metal-kernels-design-checkpoint.md).

## Result

- Metal kernels for 16-bit floats, packed matrices of all five formats, the
  paged cache and attention, `sample` and integer selections.
- Steps start without waiting, and the cache is written in place.
- Every kernel gives the CPU device's results when compiled for the CPU.

## Not Measured Yet

The speed on a Mac, and against llama.cpp. `benchmarks/engine/compare_mac.sh`
measures both in one session.
