# ADR-0306: Release builds remove proved checks

Status: Accepted. [ADR-0350](0350-proved-conditions-are-not-computed.md)
removes the condition with the check, and
[ADR-0351](0351-callers-prove-entry-checks.md) the proved checks on entry.

## Context

ADR-0220 decided that release builds remove proved checks by default once
differential tests pass. ADR-0248 added those tests. Until now the removal
needed `aura build --remove-proved-checks`.

Removal asks about more than the build's own verification does. At level
`contracts` a build solves only written checks, while removal also asks
about every bounds, overflow and divisor check. A check that cannot be
proved can cost the solver its whole limit, so one test program took over
four minutes to build.

## Decision

- `aura build` removes proved checks when its verification ran and passed.
  This includes `--lib` and `--target`, WebAssembly targets too.
- `--keep-proved-checks` keeps every check. It cannot be combined with
  `--remove-proved-checks`.
- A `--debug` build keeps every check, whatever the flags.
- `--no-verify` and level `off` keep every check, since nothing was
  verified. `--remove-proved-checks` still removes them there.
- A freestanding build has no verification step, and the differential tests
  do not run one. It keeps every check unless `--remove-proved-checks` is
  given.
- `aura run`, `aura test` and `aura bench` keep every check.
- Without a solver a plain build removes what the built-in engine proves.
  `--remove-proved-checks` stops with `AU5103`, as before.
- If the solver fails on one of these proofs, a plain build keeps every
  check, says so and goes on. Its own verification has passed by then.
  `--remove-proved-checks` stops with `AU5103`.

**Bounded work.** A plain build gives the solver one second's worth of steps
for each check. After three undecided checks in a function, only the
built-in engine answers for the rest of it (`Options::undecided_limit`).
A check that the package's level asks about was proved before the build, so
it gets the limit it had there and is always asked (`Options::passed_level`).
Left in, such a check can cost more than the code around it: a loop invariant
over a list reads the whole list each time round.
Both limits count work, not time, so the same source gives the same binary
on every machine, apart from the wall-clock backstop of ADR-0222. Undecided
answers stay in the proof cache. `--remove-proved-checks` keeps the limits
of `aura verify`.

**Only what a build reads is solved.** With `Options::sites_only` the
verifier drops each check that is neither a removable site nor erased, and
skips a site once one of its paths is open. The report then holds the proved
sites alone.

**The access keeps its form.** A `list` read or element loan that a proof
puts in range keeps its checked operation in MIR and carries a mark:
`BeginElementLoan.proved`, or a name on the read's line argument that no
program can spell. Native code reads the mark and leaves the check out.
Before, removal wrote an `IndexInRange` fact and an unchecked operation. The
ownership pass and many native passes match the checked operation, so they
missed the code and the program got slower. Without its checks `nbody` ran
1.88 times the instructions, and `markdown_render` 1.44 times. Fixed-array
accesses still use the fact.

**LLVM gets no promise.** A proved `+`, `-` or `*` is emitted as a plain
operation, not as one that cannot wrap (`nsw`). From that promise LLVM
counted the passes of more loops. It then regrouped loops over `simd` lanes,
and `benchmarks/simd/lanes.au` ran 1.33 times the instructions. The promise
gained at most 1% elsewhere. Without it a wrong proof that one of these
cannot overflow gives a wrapped value and not undefined behavior.

**Output.** A plain build prints the removal line only when it removed
something.

## Consequences

- A wrong proof can now turn a trap into undefined behavior in a default
  build. The differential tests on every pull request and each week are the
  gate. Their checked build passes `--keep-proved-checks`. Their other build
  passes `--remove-proved-checks`, which removes at least as much as a plain
  build.
- Removal stays all or nothing for a program with an open erased check, such
  as a class invariant assumed at a call. A program that imports `http`
  removes nothing today, because the verifier does not model the call that
  builds `http.Response`.

## Alternatives

- **The full limit by default.** Hard programs would build minutes slower to
  remove a few more checks.
- **Removal only at level `strict`.** Every proof is checked the same way at
  each level, so the level says nothing about whether a proof is right.
