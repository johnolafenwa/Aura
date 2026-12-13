# Checkpoint 76: Proof Steps

Phase 7 of the proof-driven roadmap ([checkpoint 70](70-proof-driven-design-checkpoint.md)):
ways for the author to show the verifier how a check follows. Decisions:
[ADR-0241](decisions/0241-by-hints-and-calc.md) (`by` and `calc`),
[ADR-0242](decisions/0242-opaque-spec-reveal-and-measured-recursion.md)
(`opaque`, `reveal`, measured recursive specs),
[ADR-0243](decisions/0243-quantifier-triggers.md) (triggers).

## Interface

Syntax, all parsed in `parser/proof_steps.rs` except triggers:

- `assert cond by expr` and `assert cond by:` plus a block. `AssertStmt`
  gains `by: Option<Vec<Stmt>>` and `proof_only`.
- `calc:` then a first term line and step lines `REL term [by hints]`.
  Desugars to proof-only asserts (`calc step N: a REL b`) plus the
  conclusion `assert first REL last` whose hints are the steps.
- `reveal name` (statement): a proof-only `assert True` with `reveals`.
- `opaque spec def` (module level): `FunctionDecl::opaque`.
- `forall(x in xs, cond, trigger=t)` / `trigger=(t1, t2)`:
  `ComprehensionClause::triggers`, from `rewrite_quantifiers`.
- `spec def` accepts `decreases`.

Sema (`sema/contracts.rs`): `check_proof_hints` (lemma-body rules, no
non-ghost assignment, no `return`), `check_reveals` (an `opaque spec def`),
`check_triggers` (pure; call, index or field read; names every bound
variable). All errors are `AU2048`.

MIR: `Instruction::ProofStep(ProofStep::{Enter, Exit{condition}, Reveal})`,
emitted only by the verification lowering (`lower_proof_steps`). Every
other lowering erases proof-only asserts, hints and reveals; backends treat
`ProofStep` as a no-op.

Verifier (`verify_proof_steps.rs`): `Enter` saves the state and makes the
path condition a fresh boolean; `Exit` restores it and assumes only the
condition. `Reveal` records `(spec, pc)`. `spec_call_by_name` turns an
opaque or measured recursive spec call into an application of
`spec!name!n` over the flattened arguments, adds the defining equation
under the reveal or measure guard, and pushes only the call's `requires`.
`prove_spec_measure` proves the measure once per function as an erased
`Decreases` obligation before any equation is used. `trigger_pattern`
emits `(! body :pattern (...))`.

## Error Cases

- A hint that assigns a program variable or returns, a `reveal` of a name
  that is not an opaque spec, a trigger that is not a call, index or field
  read or misses a bound name, a `calc` whose relations do not combine:
  `AU2048`.
- A failing `calc` step reports at its line with its step message.
- A wrong `decreases` on a recursive spec fails the measure obligation and
  the function's checks that need the equations are not proved.
- A trigger the solver cannot match makes the reading checks not modeled.

## Scope

Not covered: mutual recursion and spec methods with a measure (they keep
the eight-level limit); `reveal` across modules of a non-public spec;
`calc` over non-`int`/`bool` relations other than `==`; triggers on
comprehension forms other than `forall`/`exists`.

## Tests

`verify_proof_steps_tests.rs` (calc proved and failing step, mixed
relations refused, `by` proves and does not leak, opaque hidden until
revealed, reveal of a plain spec refused, hint effects refused, measured
recursion past the limit, wrong measure proves nothing, spec `decreases`
accepted, trigger proved and refused, no `ProofStep` in runtime MIR),
`parser/proof_steps.rs` (relation composition) and `verify_proof_steps.rs`
helpers.
