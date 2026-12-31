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
- [Checkpoint 112](../architecture_docs/112-inference-scheduler-design-checkpoint.md),
  ADR-0367, ADR-0369 and the manual page.

## Verification

VERIFICATION_PLACEHOLDER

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
