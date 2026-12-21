# Standard Library Contracts

Phase 8a of the proof-driven plan: every function of the Aura-source
standard library is proved or trusted with a reason, and every public one
has a contract or a written reason why it has none. ADR-0290 and ADR-0291
record the decisions.

## Measure

`aura verify --std <module> --report --format json` gives each function's
status and the spec lints. Before this work, the 23 source modules had
about 555 public functions without a contract and 160 runtime-checked
functions. After it, `aura verify --std all --strict` passes: no
runtime-checked or failed function and no lint.

## Rules Used

- State only what holds for every input. Tensor shapes broadcast, so an
  elementwise member's shape is not its receiver's.
- Add a `requires` only for a condition the body already traps on, so no
  call that ran before now stops.
- Prove first. Trust only a body that reads a host result, a float or a
  shape the verifier cannot follow, and say which in the reason.
- A trusted function keeps its run-time checks: a hot one states only
  cheap clauses.
- `old()` of a list copies it, and on a host store it forces a copy of
  the whole store. Use `old(self.spec_method())` instead.
- A class invariant on private fields of a class users construct breaks
  their programs with `AU5104`. Keep such facts in `requires` and
  `ensures`.

## Gaps Left

- Host contract files cannot name an Aura-source type, import a source
  module, use `forall`, or call `is_ok()` on a `Result` whose error is
  `io.Error` without recursing. A clause `match` cannot call a method on a
  bound name or bind `case T as x`.
- A host `ensures` on an optional tuple does not reach callers.
- `Lookup` values built in a function are not modeled, so trusted
  wrappers state lookup facts.
- `io`, `net` and `process` have no cheap fact to state. `json.parse` and
  `json.dumps` keep no host contract: one on `parse` recursed in the
  compiler, and one on `dumps` changed trap call chains.
- The verifier has no per-lane model of the SIMD integer operators, so a
  caller of `a + b` on `I64x4` gets no overflow obligation.
