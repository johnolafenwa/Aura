# Proof-Driven Aura: Design Checkpoint

Status: **Ratified 2026-12-02 by the owner.** The owner accepted every
recommendation in the [Ratification Record](#ratification-record). The
decisions are recorded in
[ADR-0220](decisions/0220-proof-driven-language.md).

Date: 2026-12-02. Source baseline: main @ 99eb9263.

This checkpoint makes proof-driven development the stated identity of Aura.
It defines the vocabulary, the workflow, the principles every later change is
measured against, and the order of the work. No compiler change ships with
it.

## The Identity

Aura is a proof-driven language. A function is written in two parts, in
this order:

1. **The proof statements.** The contract: what the function requires, what
   it ensures, the invariants of its loops and classes, and later the
   refinements in its signature.
2. **The code.** The body, which the compiler checks against the contract.

When the code does not agree with the contract, the build says so before the
program runs, and names the input that breaks it. The contract comes first
because it is the part a reader, a reviewer, or another agent can check
quickly. The body is the part most likely to be wrong.

Most code is now written by agents. An agent can produce a plausible body
faster than anyone can review it, so the useful question is no longer "does
this look right" but "does this meet its contract". Aura is built so that a
machine answers that question on every build. That applies to every kind of
program Aura targets: agents and their tools, training and inference
infrastructure, services, and systems code.

### What "proof" means in Aura

A proof in Aura is a **contract checked automatically**. The compiler turns
each contract clause and each implicit check (overflow, zero divisor, index
range, missing key) into an obligation, and an automatic prover shows that
no input allowed by the contract can break it. The prover is a built-in
engine for the common cases and an SMT solver (Z3) for the rest.

Aura is not a proof assistant in the style of Lean, Coq or Isabelle. Nobody
writes a proof term or a tactic script for ordinary code. The programmer
writes the contract, and the machine finds the proof. When the machine needs
help, the help is a few statements in Aura itself: a loop invariant, an
`assert`, a `lemma def`, a ghost value, and later `calc` chains and `by`
blocks. The owner set Lean aside on 2026-12-02.

### Vocabulary

| Term | Meaning |
| --- | --- |
| proof-driven | The workflow: contract first, then code, with the build checking one against the other. Used in positioning and docs. |
| contract | The `requires`, `ensures`, `invariant` and `decreases` clauses of a function, loop or class, and refinements in signatures. |
| obligation | One fact the prover must show, such as "this `ensures` holds on this path" or "this addition cannot overflow". |
| proved | The built-in engine or the solver showed that no input allowed by the contract breaks the obligation. Used for results. |
| runtime-checked | Not proved, either because the prover could not decide or because it depends on something not modeled. The check stays in the program and traps if broken. |
| trusted | Marked `@trusted("reason")`. The body is not proved; callers rely on its contract, and the contract is checked at the boundary at run time. |
| failed | A contract clause has a counterexample, or a `@verified` function has an open check. The build fails. |

"Verified" stays the name of the command (`aura verify`) and of the
`@verified` marker. Results always say "proved", never "verified", because
"proved" has the precise meaning above.

## Starting Point

Aura already has the core of a proof-driven language. `aura verify` proves
`requires` and `ensures` clauses, loop invariants, termination measures,
class invariants, trait contracts, quantifiers, `spec def`, `lemma def` and
ghost locals, along with the absence of overflow, zero divisors, bad indexes
and missing keys. It keeps a per-function proof cache, writes JSON, works on
packages and feeds the editor. Every contract is also a runtime check, so an
unproved fact already has a safe fallback. The ownership rules mean no heap
model is needed ([checkpoint 23](23-verification-design-checkpoint.md)).

What is missing is making it unavoidable:

- `aura build`, `aura run` and `aura test` never verify.
- A check that is not proved is easy to miss. There is no per-function status
  and no source marker for trusted code.
- Facts that belong in a type, such as "a non-empty list" or "a tensor of
  shape `(B, T, C)`", can only be written as clauses.
- Every obligation pays a solver round trip, and wall-clock limits vary by
  machine.
- Nothing catches a contract that says too little.
- 44 of about 3,980 `.au` files in the repository have contracts, and one of
  21 stdlib modules.

## Principles

Every later change to the language, compiler, tools and docs is measured
against these.

1. **Contract before code.** The language, templates, tools, book and
   examples present the contract first. A body may be a `todo` stub while
   callers are checked against the contract.
2. **No silent gaps.** Every obligation ends as proved, runtime-checked,
   trusted or failed, and the report says which. Nothing is skipped quietly,
   and "not modeled" is never reported as proved.
3. **Proved by default.** Verification runs inside the normal build. Turning
   it off is explicit and shows in every report.
4. **One pipeline.** Refinement types, shape types and contracts all lower to
   the same obligations. The built-in engine is a fast first tier over those
   obligations, not a second proof system.
5. **Fast enough to leave on.** Unchanged functions come from the proof
   cache, the built-in engine answers common facts without a solver, and
   resource limits are deterministic so every machine gets the same answer.
6. **Specs must say something.** A contract that is too weak is a defect.
   Lints, `example` clauses and spec mutation testing find contracts that
   accept wrong code.
7. **Made for agents.** Every step has machine-readable output: typed
   counterexamples, the path taken, a fix category and a stable id.
8. **Honest about limits.** A proof covers the checks and contracts it names.
   It does not cover I/O results, timing, other processes, exact float values
   or GPU kernels, and docs and reports say so.
9. **Sound before fast.** A proved check may be removed from a release build,
   so a wrong proof is a memory-safety bug. Every engine proof is
   cross-checked against Z3 in CI, and removal waits on differential tests.

## The Proof-First Loop

An agent or a person writes a function in four steps, and the tools answer
at each one. Steps marked *planned* do not exist yet.

1. **Write the contract with no body.** A `todo` body compiles, traps if run,
   reports as runtime-checked, and lets callers be verified against the
   contract (*planned*).
2. **Check the contract alone.** The verifier proves the contract can hold
   (`AU5120` today), checks `example` clauses against it (*planned*) and flags
   a contract that says nothing about the result (*planned*).
3. **Write the body.** The build proves it against the contract (ADR-0224).
   A failure comes back with the input that breaks it.
4. **Harden the spec.** `aura verify --mutate` breaks the body on purpose; a
   broken body that still verifies shows where the contract is too weak
   (*planned*).

The intended shape of step 1, in planned syntax:

```text
def clamp(x: int64, lo: int64, hi: int64) -> int64 where lo <= result <= hi:
    requires lo <= hi
    ensures result == x or result == lo or result == hi
    example clamp(5, 0, 10) == 5
    example clamp(-3, 0, 10) == 0
    todo
```

## Three Layers Of Proof

1. **Built in.** Refinement types (`int64 where 0 <= self < 100`,
   `xs: list[T] where len(xs) > 0`) and symbolic tensor shapes
   (`Tensor[float32, (B, T, C)]`) in signatures. A built-in engine in the
   compiler (linear integer arithmetic, equalities, lengths and bounds)
   settles them in milliseconds and reports failures like type errors.
2. **Solver fallback.** Obligations the engine cannot settle (nonlinear
   arithmetic, quantifiers, strings, bit tricks, floats) go to Z3 with
   deterministic resource limits.
3. **Proof steps.** `lemma def`, ghost locals and `assert` today; `calc`
   chains, `by` blocks on one assertion and quantifier triggers later.

## Verification Levels

A package sets its level in `Aura.toml` (implemented by ADR-0224):

| Level | The build fails when |
| --- | --- |
| `contracts` | a written contract clause (`ensures`, `invariant`, `assert`, refinement) is not proved. The default. |
| `strict` | any check is not proved, including overflow and index checks. The default for new packages from the last phase. |
| `off` | never. Must be written explicitly, and shows in every report. |

`--no-verify` skips verification for one command and says so in the output.

## Roadmap

The full plan, with the scope of each phase, owners and success measures, is
the document "Aura: proof-driven language plan and roadmap". In short:

| Phase | Scope | Release |
| --- | --- | --- |
| 0 | This charter and ADR-0220 | 0.19 |
| 1 | Per-function status, `@trusted` and `@verified`, `todo` stubs, JSON report v2, deterministic limits | 0.19 |
| 2 | Verification inside `aura build`, `run` and `test`; levels; bundled Z3; editor status | 0.19 |
| 3 | Refinement types, tensor shape types, the built-in engine (`aura-proof` crate) | 0.20 |
| 4 | Spec lints, `example` clauses, spec mutation testing, contract-generated tests | later |
| 5 | Proof-first templates, agent guide, evaluation suite | later |
| 6 | Stdlib contracts, concurrency, floats, tensor dtype and device, coverage leftovers | later |
| 7 | `calc`, `by`, triggers, proof stability report | later |
| 8 | Stdlib, examples and book rewritten proof first; `strict` for new packages; proved checks removed in release builds | the proof-driven release |

Phases 1 and 3 start together after this charter. Numbers reserved for the
programme:

| Work | ADRs | Checkpoints | Diagnostics |
| --- | --- | --- | --- |
| Charter | 0220 | 70 | none |
| Phase 1 | 0221 to 0227 | 71 | AU5150 to AU5169, AU2150 to AU2159 |
| Phase 3 | 0228 to 0239 | 72 to 75 | AU5170 to AU5189, AU2160 to AU2164 |
| Phase 4: lints, examples, `aura spec` (checkpoint 72) | 0231 to 0234 | 72 | AU5170 to AU5179, AU2156 to AU2159, AU2163, AU2164 |
| Later Claude phases | 0240 to 0244 | 76 to 77 | none yet |
| Phase 7: proof steps and the stability report (checkpoints 76, 77) | 0241 to 0244 | 76 to 77 | AU5165 to AU5169 |
| Codex: spec mutation testing and the agent evaluation suite | 0245 to 0249 | 78 to 79 | AU5190 to AU5199, AU2165 to AU2169 |

## Ratification Record

The owner decided on 2026-12-02 to take every recommendation:

1. **What fails the build.** Written contract clauses must be proved, as level
   `contracts`. New packages switch to `strict` in phase 8. Today 1,748 of
   about 5,350 fixture checks fail on unconstrained inputs, so `strict` first
   would fail almost every existing program until refinement types exist.
2. **Solver distribution.** Releases bundle a pinned Z3; `--solver` still
   picks another. Proved-by-default must give the same answer everywhere, and
   the proof cache keys on the solver version.
3. **Refinement syntax.** `T where cond`, naming the parameter, with `self`
   in type aliases and fields. It reads like the rest of Aura, and `self`
   already means the value in class invariants.
4. **Built-in engine.** Aura writes its own small engine in Rust rather than
   embedding an SMT library: a small fragment, deterministic, with
   explainable errors and no new dependency. Z3 stays for the rest.
5. **Missing contracts.** A warning by default and an error at `strict`. This
   keeps scripts and tests easy while packages that opt in get the rule.
6. **Proved checks in release builds.** Removed by default once the phase 2
   differential tests pass. This is the speed payoff of proofs.
7. **Breaking changes.** The [clean-slate policy](decisions/0057-clean-slate-pre-adoption-policy.md)
   applies: no compatibility mode, with `--no-verify` as the escape.
8. **Naming.** "Proof-driven" in positioning and docs, "proved" for results.
9. **Releases.** 0.19 ships phases 1 and 2, 0.20 ships phase 3, and phase 8 is
   the proof-driven release.
