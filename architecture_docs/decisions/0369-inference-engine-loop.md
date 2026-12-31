# ADR-0369: One task runs the model, and steps overlap

Status: Accepted.

## Context

A GPU waits whenever the next step is not ready when the last one ends. The
next step depends on the tokens of the last one, so a simple loop reads them
first and leaves a gap in every step.

## Decision

- **Two steps under way.** The loop plans a step while the model runs the one
  before. A token that is not known yet is named by its place in that step,
  and the GPU fills it in.
- **Ends are seen one step late.** The extra token of an ended request is
  dropped. Its pages are free once no unfinished step uses them.
- **One step holds everything.** The next token of every running request comes
  first. Pieces of prompts fill the rest, up to a size that wastes little.
- **Guesses.** A row can add guesses of its next tokens and check them in one
  step. A wrong guess is written over. Rows guess only while few requests run,
  because a guess needs the text of the last step and so gives up the overlap.
- **Pausing.** When pages run out, the request that started last gives its
  pages back. It starts again later with its answer so far as its prompt.
- **One task owns the model.** Every HTTP request has a task of its own. It
  sends work through one queue and gets its tokens through another, so no lock
  is held while the model runs.

## Consequences

- The model sees at most two unfinished steps.
- An error of the model ends every request, and the server stops.
- A paused request reads its prompt again, unless its pages are still shared.
