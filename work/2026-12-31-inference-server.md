# Inference Scheduler and Server

## Goal

The part of the 0.20 inference engine between HTTP and the model: which
requests run in each step, which cache pages they use, and an OpenAI-style API
with streaming.

## Work Completed

- `examples/packages/inference/src`: `step`, `pages`, `prefix`, `cache`,
  `batch`, `guess`, `schedule`, `worker`, `api`, `stops`, `words`, `serve`,
  `standin` and `main`.
- `net.HttpExchange` can move to a task. One list of such resources serves the
  checker and the MIR validator. ADR-0368.
- A task started in an imported module runs that module's function.
- Modules share what they import instead of copying it.
- The verifier keeps the class invariant of an object that a loop changes only
  through calls. ADR-0365.
- A build asks about a check that its level has proved with the full limit, so
  a slow proof no longer leaves its condition in the program. ADR-0306.
- A `lemma def` call and `ghost` code no longer hide the checks after them from
  a build. The verifier numbers their code apart from the program's.
- [Checkpoint 112](../architecture_docs/112-inference-scheduler-design-checkpoint.md),
  ADR-0367, ADR-0369 and the manual page.

## Verification

- `aura verify --strict` proves every check of the package. A build of
  `src/main.au` reports 5,138 of 5,138.
- That build leaves out 2,027 checks. It takes 90 s when the proof cache holds
  every answer and about 8 minutes from an empty one, with 2.1 GB of memory.
- 300 random requests with guesses, pauses and few pages give the same answers
  as the stand-in model asked directly.
- With Qwen3-0.6B on the CPU, the server completes "The capital of France is"
  with " Paris. The capital of France is also the capital of the". The CPU path
  is for checks only: it takes seconds a step. No GPU run yet.
- With the stand-in model, 64 places and 4,096 pages, one request takes 0.14 ms
  a step and 64 at once take 0.3 ms, HTTP and the test client included. 256
  requests from 128 connections all get whole answers, 35,000 tokens a second.
  Measured on 4 shared cloud cores, with the change to nested objects of
  ADR-0395. Without that change a step of this size takes over 30 s.

## Findings for Proofs of This Size

- A flat table with a fixed stride proves. A list of lists does not.
- `opaque spec def` works on numbers and lists, not on objects. After
  `reveal name`, state the fact again with `ghost holds = name(...)`.
- A loop that changes an object keeps its class invariant and nothing else, so
  a `spec def` that names the rest goes in the loop's `invariant`.
- For a list of objects, `forall(k in range(len(xs)), ok(xs[k]))` proves where
  `forall(x in xs, ok(x))` does not.
- `import x as y` in an imported module can keep every proved check of the
  program. The package avoids it.
- `aura fmt` is not stable on a long `and` chain that ends in a call: a second
  run changes the first one's layout. The package's four such lines are split.

## Follow-Up

- Guesses from a draft model.
- Structured output and several answers for one prompt.
