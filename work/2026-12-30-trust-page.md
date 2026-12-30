# Trust Page

## Goal

One public page that lists what Aura's proofs trust and their known gaps, so
a reader can decide how far to rely on a proved function.

## Work Completed

- [What Proofs Trust](../docs/manual/trust.md), linked from the manual, the
  home page, the README, the book and `SECURITY.md`.
- `scripts/generate_trust_list.py` writes the list of trusted library
  functions from the source, and the Docs workflow checks it.
- [ADR-0340](../architecture_docs/decisions/0340-trust-page.md).

## Verification

- `scripts/test_generate_trust_list.py`, the documentation site build, and
  `check_doc_examples.py --verify` on the changed pages.
- With a release build: the claims about unmeasured recursion, a trusted
  function that breaks its `ensures`, `Deque.at`, and what `aura build`
  removes. The fixed findings of the 2026-12-18 soundness review were tried
  again on the verifier, and none proves or removes a check wrongly.

## Follow-up

- Fuzz the proof engine's parser.
- Compare freestanding builds with and without checks.
