# ADR-0379: A draft model guesses ahead inside the engine

Status: Accepted.

## Context

A model reads several tokens in one step for little more than the time of
one, because the time goes into reading its weights from memory. So an engine
can guess the next tokens, run them all in one step, and keep those the model
picks itself. Both `vLLM` and `llama.cpp` can do this. EAGLE-3 draft models
are published for the models Aura runs. Such a model is one layer that reads
three hidden rows of the large model.

## Decision

- The engine runs EAGLE-3 draft models in the format of the `speculators`
  library: `src/draft.au`. `Settings.draft` names its folder.
- A guess is kept only when it equals the token the model picks at that
  place. A pick depends on the scores, the seed and the place alone
  (ADR-0363), so guessing changes the time and not the picking rule. It holds
  for every sampling setting, and no acceptance test with chances is needed.
  A step of another shape can round scores differently, as batching does.
- The draft model reads every token of every step, prompts too, and writes to
  a cache of its own that uses the same pages. The scheduler has one page
  table to manage, and a shared beginning of two texts needs nothing more.
- For each token the draft model needs the token after it. That is the next
  one of the step, or the id picked in this step when the next is a guess or
  there is none. The last token of a prompt part that continues in a later
  step gets another id, which can make a later guess worse and never changes
  an answer.
- A step asks for guesses with `Step.drafts`. The guesses are made at the
  start of that step and go into it on the device, so a round waits for the
  device once. `finish` returns them after the picks, and the scheduler
  compares.
- Guesses are the best token of the draft model, whatever the sampling.
- The ids leave the device before the draft model reads the step, so the
  scheduler works while it does.

## Consequences

- A step with drafts waits for the step before it. Steps without drafts
  overlap as before, and pay only for the draft layer.
- Whatever wrong guesses wrote in the caches is written over, because the
  next step of the text starts at the first wrong one.
- How often published models guess right, and what that is worth, is not
  measured yet: it needs a GPU. `benchmarks/engine` has a `guess=` mode.

Completion: `test_a_draft_model_makes_the_reference_guesses` compares ten
rounds of guesses with a PyTorch version of the same model.
