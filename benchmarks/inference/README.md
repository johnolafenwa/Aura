# Serving a Language Model: vLLM, llama.cpp and Aura

This benchmark sends the same requests to vLLM, llama.cpp's server and Aura's
inference engine on one NVIDIA GPU, and compares their speed. Each engine
runs as its own HTTP server, one at a time.

```sh
bash benchmarks/inference/setup_pod.sh /root/inference-bench    # vLLM, llama.cpp, models, prompts
python3 benchmarks/inference/compare.py run                     # adds rows to results.jsonl
python3 benchmarks/inference/compare.py profile                 # GPU time in each step, needs nsys
python3 benchmarks/inference/compare.py report                  # Markdown tables
```

`run_pod.sh` does all four without anyone watching. It needs about 80 GB of
disk and a GPU with 48 GB of memory. A run that stops can start again and goes
on from the rows it has.

There are no results in this page yet.

To add Aura, build its server and name the command that starts it. Z3 must be
on `PATH` for the build. Without it, `aura build` keeps the checks that it could
have proved, and each step becomes thousands of times slower.

```sh
AURA_SERVER="/path/to/inference serve" python3 benchmarks/inference/compare.py run --engines aura
```

## What Is Compared

The models are Qwen3-8B and Qwen3-0.6B.

| | vLLM 0.36.0 | llama.cpp `4a146316` |
| --- | --- | --- |
| 16-bit weights | the published files, `bfloat16` | the same weights as GGUF, `BF16` |
| 4-bit weights | AWQ for 8B, W4A16 for 0.6B | GGUF, `Q4_K_M` |
| Guessing ahead, 8B only | EAGLE-3 draft model, 3 tokens | the same draft model, 3 tokens |

Aura reads the 16-bit files that vLLM reads and the 4-bit file that llama.cpp
reads. The 4-bit formats of vLLM and llama.cpp differ, so compare 4-bit speed
within one format.

Every measure uses prompts of 512 tokens and answers of 256, unless it says
otherwise:

- **One request:** the tokens per second a reader sees after the first token.
- **8, 32 and 128 requests:** all answer tokens over the whole time, prompts
  included, with that many requests open at all times.
- **First token:** the wait after a 2,000-token prompt, on an idle server and
  with 32 other requests running.
- **Start to first answer:** from launching the server to one finished token.
  The files are in memory by then, and vLLM has its compile cache.
- **GPU time in one step:** how long the GPU works in each step, from a
  recording by Nsight Systems. The rest of the step is time the GPU waits.

## How the Comparison Stays Fair

- **Same tokens.** `prompts.py` builds the prompts once, from the public
  Dolly instructions. Engines receive token ids, so their tokenizers do not
  matter. Answers are greedy and have a fixed length. An answer of any other
  length fails the run.
- **Each engine at its best.** vLLM runs in its default mode, and in the modes
  its docs name for few and for many requests. llama.cpp runs with its defaults
  and with larger batches, fewer CPU threads and sampling on the GPU. The report
  shows the better one for each measure and names it.
- **No reuse.** Prompts do not repeat within a server, and prefix caches are
  off in every engine.
- **Repeats.** Each server starts twice, and each cell runs twice in each
  start. The report shows the median, the lowest and the highest.
- **Checked answers.** The report shows how far each engine's text agrees with
  vLLM's at 16 bits. A fast engine with wrong answers shows up there.

To change the tuning, edit `vllm` or `llama` in `compare.py`. `compare.py plan`
prints every command.
