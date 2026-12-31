# ADR-0340: One public page lists what proofs trust

Status: Accepted.

## Context

`aura build` leaves out the checks it proves (ADR-0306), so a built program
relies on the verifier, the solver and more. That was spread over the
verification page, `SECURITY.md` and work notes. The trusted functions of
the standard library were listed only in the source.

## Decision

- [What Proofs Trust](../../docs/manual/trust.md) is the one page for this. It
  says what proved means, each trusted part and whether a run catches an
  error in it, the known gaps, and how the trusted parts are tested.
- `scripts/generate_trust_list.py` writes its list of library functions from
  the `@trusted("reason")` markers under `crates/aura-compiler/std/`. The Docs
  workflow runs it with `--check`, so a new marker without a page update
  fails. A marker the script cannot read is an error.
- A change that adds a trusted part, removes one, or opens or closes a known
  gap updates the page in the same pull request.
- An unfixed soundness hole is reported privately first, as `SECURITY.md`
  says. It goes on the page once it is fixed or the owner decides to publish
  it.

## Consequences

- The reason in each library marker is public text. Write it for a reader who
  does not know the compiler.
- Only the function list is checked. The rest of the page is prose that a
  reviewer keeps true.

Completion: `scripts/test_generate_trust_list.py`, and
`npm run docs:trust:check` in the Docs workflow.
