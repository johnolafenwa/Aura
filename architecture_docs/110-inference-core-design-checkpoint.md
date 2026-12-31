# The GPU Core of the Inference Engine

This checkpoint covers what a fast language model step needs from the tensor
module, and the models that use it. Decisions: ADR-0360 to ADR-0364,
and ADR-0379 for guessing ahead.

## Parts

| Part | Where |
| --- | --- |
| 16-bit `bfloat16` tensors, and weights that go from file to device as they are | `tensor_host.rs`, `tensor_weights.rs` |
| Page table, cache writes, attention | `tensor_paged.rs` (meaning), `tensor_paged_codegen.rs` (CUDA C) |
| Picking tokens | `tensor_sample.rs` (meaning), `tensor_paged_codegen.rs` |
| Started work and copies that do not wait | `tensor_cuda_host.rs`, `tensor_cuda.rs` |
| Aura functions and their contracts | `std/tensor.au` |
| Qwen3 and Llama layers, and the runner the scheduler drives | `examples/packages/inference/src/` |

`tensor_paged.rs` and `tensor_sample.rs` say what each operation computes and
are the CPU device. The CUDA text is tested against them.

## One Step

1. The scheduler gives a `Step`: tokens, rows, positions, pages, and the
   places whose next token it needs.
2. `Engine.begin` makes the page table and the input lists, builds the layers
   as one expression, and calls `start`.
3. A token that the step before picked is read on the device from that step's
   result. The result always has the same length, so the kernels of a step do
   not depend on the step before it.
4. `Engine.finish` waits for the oldest step and reads its tokens.

The shapes of a step are the number of tokens and the number of wanted
places. `make_engine` runs every pair once with tokens that belong to no
text, so no kernel is compiled later. `Runner.compiles` counts those that
are.

## Guessing Ahead

With a draft model a step can have `drafts`, one for each text to guess for.

1. `Engine.guess` takes the draft model's hidden row of the last token the
   text kept, from the step before, and makes `Limits.guesses` ids. Each one
   after the first is a small step of the draft model.
2. The step reads those ids like the picks of an earlier step, and wants a
   token after each.
3. After the picks, the draft model reads the hidden rows of the whole step.
   Its rows at the wanted places are kept for the next drafts.
4. `finish` gives the picks and then the guesses.

`make_engine` prepares each number of drafts with one shape of step.

## In Place

A cache write is a new tensor in the program. The plan of a step knows which
input buffers nobody holds after it, and an operation marked `Onto` writes
into such a buffer. When another handle is alive, the device copies the cache
first. `COMPILED_PLANS` and the tests of `tensor_paged_tests.rs` cover both.

## Tested Without a GPU

- `AURA_TEST_KERNEL_SOURCES=<dir>` makes the runtime tests write each
  generated source. `scripts/check_cuda_kernels.py <dir>` compiles them with
  NVRTC, which needs no GPU.
- The kernels also run as C++ on the CPU in the runtime tests.
- `benchmarks/engine/check_gpu.sh` runs the checks and timings that
  need an NVIDIA machine.

## Known Gaps

- Only Qwen3 models load from GGUF files.
- A model is one GPU's. The Metal
  kernels are in [checkpoint 122](122-metal-kernels-design-checkpoint.md).
- The scores are `bfloat16` before a token is picked, as in `transformers`,
  so two close scores can round to equals.
- `xs + [y] * n` fails at run time when `xs` is a comprehension. The engine
  avoids that form.
