# Inference Comparison Runs

## Goal

Measure vLLM and llama.cpp on the A40 before Aura's inference engine is built,
then run Aura through the same workloads.

## Work Completed

- `benchmarks/inference/load.py`: a load generator for any server with an
  OpenAI-style `/v1/completions` stream.
- `benchmarks/inference/prompts.py`: prompts of exact token counts from a
  pinned public data set.
- `benchmarks/inference/compare.py`: starts each server, measures it, records
  GPU time in each step, and writes the report.
- `benchmarks/inference/setup_pod.sh` and `run_pod.sh`: install both engines
  and the models at pinned versions and run everything unattended.
- `npm run test:bench-inference`, part of the CI gate.

## Verification

- 13 unit tests against a stand-in server.
- A run of `compare.py` against a CPU build of llama.cpp at the pinned commit
  with Qwen3-0.6B at 4 bits.
- The EAGLE-3 draft model converts for llama.cpp, and that build answers with
  Qwen3-8B at 4 bits and the draft model.
- All six cells of `compare.py` against Aura's server with its stand-in model.
  At 128 requests the load generator took 21,800 tokens per second, far above
  what the engines can give on this GPU.
- Not run yet, because each needs the GPU: `setup_pod.sh`, vLLM, the CUDA
  build of llama.cpp, and the Nsight Systems recording.

## Follow-Up

- Run the baselines on the A40 and add the results to the README.
- Add the build of Aura's server to `setup_pod.sh` when it exists.
