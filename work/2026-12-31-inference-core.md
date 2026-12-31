# The GPU Core of the Inference Engine

The first part of the 0.20 inference engine: what a language model step needs
from the tensor module, and Qwen3 and Llama models that use it.

## Result

Qwen3-0.6B in `bfloat16` picks the same tokens as Hugging Face
`transformers` 5.27.1: 72 of 72 over three texts, both one text at a time and
with the three sharing every step. This ran on the CPU device. **Nothing has
run on a GPU yet**, so no speed is known.

## What Changed

- `Tensor[bfloat16]`, and 16-bit weights that go from the file to the device
  without a `float32` copy.
- `page_table`, `write_pages`, `paged_attention`, `sample`, `start`,
  `rms_norm`, `rotary_rates`, `rotary_table` and `compiled_plans` in
  `std/tensor.au`.
- `examples/packages/inference`: `config.au`, `model.au`, `engine.au`, and
  `benchmarks/engine`, which checks and times a model without a server.

The design is in [checkpoint 110](../architecture_docs/110-inference-core-design-checkpoint.md).

## Guessing Ahead

`src/draft.au` runs an EAGLE-3 draft model (ADR-0379). On a made-up model of
seven layers its guesses equal those of a PyTorch version in all ten rounds,
for two texts that share every step, one with an accepted guess. The
published draft model for Qwen3-8B has not run yet, so nothing is known about
its speed or how often it is right.

## Time Before Each Step

The program's own time for a step of Qwen3-0.6B
with 4-bit weights was 10 ms: 2,721 operations
were described, collected and hashed again each time. The engine now keeps a
step in a `tensor.Replay` and `prepare` runs each shape twice, so that no
later step is described. With stand-ins for the CUDA libraries that do
nothing, a step went from 10.4 ms to 1.2 ms, with 623 kernel launches and no
copy of the cache. A real driver adds its own time for each launch, which was
not measured.

The replayed steps were checked by making the CPU device wait like a GPU: the
three parts of a step (guesses, ids, draft rows) ran by replay 59 times in the
tiny-model tests, and the tokens and guesses still equal the reference.

## Proofs

`aura verify --std tensor --strict` proves 406 of 406 checks. The package is
`strict`: the step code that turns a scheduler's step into device input is
proved. The functions that only join tensor operations are `@trusted`, because
the verifier does not model `index_select`, `expand`, or tensors held in a
list of layers. The runtime checks their shapes.

## Left

- Run `benchmarks/engine/check_gpu.sh` on an NVIDIA machine, then
  measure against vLLM and llama.cpp.
- A Llama model has the layers but was not compared with `transformers`.
- Metal kernels for the paged operations and `sample`.
