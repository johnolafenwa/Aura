# The Inference Scheduler and Server

`examples/packages/inference` serves a language model over HTTP. This page
covers the part between the network and the model: the cache pages, the
scheduler, the loop and the server. ADRs
[0367](decisions/0367-proved-paged-cache.md),
[0368](decisions/0368-http-exchanges-move-to-tasks.md) and
[0369](decisions/0369-inference-engine-loop.md) record the decisions.

## Modules

| Module | Job |
| --- | --- |
| `step` | What a step holds, the sizes of a model, and the `Runner` trait a model implements |
| `pages` | The pool of cache pages, and which row holds which |
| `prefix` | Finds the shared page of an opening by its text |
| `cache` | Joins the two: rows grow, share, publish and drop pages |
| `batch` | Fills one step, one run of tokens for each row |
| `guess` | Guesses the next tokens from repeats in the text |
| `schedule` | Decides what runs in each step, and takes the results in |
| `worker` | The loop that keeps two steps under way |
| `api`, `stops`, `words` | The OpenAI format, stop texts, and text to tokens and back |
| `serve`, `main` | The HTTP server and the command line |
| `standin` | A stand-in model for tests and for timing the scheduler |

## One Step

`Schedule.plan` empties the rows of ended requests, gives rows to waiting
ones, and fills a `Batch`. The next token of every running request goes in
first, with guesses when few run. Pieces of prompts fill the rest.
`Schedule.seal` fills the step up to one of the sizes the model has compiled
and adds the page table. `Runner.begin` starts it. `Runner.finish` gives one
id for each place asked for, and `Schedule.settle` takes them in.

## Shape of the Proof

Each module states what always holds as an `opaque spec def` over plain lists
of integers, and each method reveals only the ones it needs. The solver then
sees one `forall` at a time. Three rules came out of it:

- Pass lists to an opaque definition, not the object that holds them. An
  object argument is opened anyway.
- After `reveal name`, add `ghost holds = name(...)` for the values on entry.
  The reveal alone does not open a fact that was assumed before it.
- A loop that changes an object through calls keeps its class invariant and
  forgets the rest. State the rest in the loop with a `spec def`.

## Text and Tokens

One task owns the tokenizer. A request sends it a prompt through a queue and
waits for the ids. The bytes of each token go into one table behind a mutex at
the start, so streaming an answer needs no trip to that task. A `Mutex` holds
plain lists here, because the verifier knows no class invariant of an object
it takes out of one.

## Where It Is Checked

- `aura verify --strict` proves the package.
- `tests/schedule.au` runs random requests against the stand-in model and
  compares every answer with the one the request gives alone.
- `crates/aura/tests/inference_server.rs` builds the server and talks to it
  over HTTP.

## Gaps Left

- That the answers are right is tested, not proved.
- A client that leaves is noticed at the next write. A request that is not
  streamed runs to its end.
- One prompt for each request, one answer for each prompt.
