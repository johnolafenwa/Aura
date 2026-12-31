# ADR-0364: Rotary positions come from a table made in `float64`

Status: Accepted.

## Context

Llama and Qwen models turn each query and key by angles that grow with the
position. In `float32` an angle at position 100,000 has lost about five of
its seven digits. Models also differ in their rates: Llama 3.1 slows some of
them.

## Decision

- `rotary_table(rates, count, device)` computes the cosines and sines of
  every position in `float64` once and keeps them as `float32`.
  `rotary_rates(width, base)` gives the usual rates, and a program can pass
  its own.
- `RotaryTable.rotate(x, positions)` picks the rows of a step and turns `x`
  in `float32`, also for a 16-bit `x`. Hugging Face `transformers` rounds the
  table of a `bfloat16` model to `bfloat16`; Aura does not.
- `rms_norm(x, weight)` adds its squares in `float32` for 16-bit tensors.

Completion: `a_paged_cache_gives_the_attention_of_whole_texts` and the
comparison with `transformers` in the engine's tests.
