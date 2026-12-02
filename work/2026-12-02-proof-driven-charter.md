# Proof-Driven Charter

Date: 2026-12-02.

## Goal

Phase 0 of the proof-driven plan: record John's 2026-12-02 direction that
Aura is a proof-driven language, where proof statements come before code,
and the nine decisions he accepted the same day.

## Work Completed

- `architecture_docs/70-proof-driven-design-checkpoint.md`: identity,
  vocabulary, principles, the proof-first loop, the three layers of proof,
  verification levels, roadmap, number reservations per phase, and the
  ratification record.
- `architecture_docs/decisions/0220-proof-driven-language.md`: the decision.
- `docs/positioning.md`, `README.md` and `AGENTS.md` state the identity.
  User pages describe only what `aura verify` does today, and say once that
  the build does not run it yet.
- `docs/public/llms*.txt` regenerated.

## Verification

- `python3 scripts/generate_llms.py --check` passes.
- `python3 -m unittest scripts/test_aura_identity.py scripts/test_generate_llms.py scripts/test_release_metadata.py`.
- The `clamp` and `average` examples are unchanged from the compiled ones.

## Follow-Up

Phase 1 ("Give every function a proof status") and phase 3 ("Build
refinement types and proof engine") run in their own threads with the
numbers checkpoint 70 assigns.
