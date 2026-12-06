# ADR-0224: Verification runs in every build

Status: Accepted.

## Context

Checkpoint 70 makes Aura proof-driven, and its third principle is "proved by
default": verification runs inside the normal build, and turning it off is
explicit. Until now `aura build`, `aura run` and `aura test` never verified,
so a contract that did not hold was found only by a separate `aura verify`
run or by a trap at run time. The owner decided on 2026-12-02 that written
contract clauses must be proved at level `contracts`, that `strict` comes
later, and that `--no-verify` is the escape under the clean-slate policy of
ADR-0057.

## Decision

`aura build`, `aura run` and `aura test` verify the program before they
compile or run it. The step reads the proof cache, so a function whose
queries have not changed is not solved again.

**Levels.** A package sets its level in `Aura.toml`:

```toml
[verify]
level = "contracts"   # or "strict" or "off"
```

| Level | The command stops when |
| --- | --- |
| `contracts` | a function is `failed` (ADR-0221): a written check (`assert`, `requires` at a call, `ensures`, loop `invariant`, `decreases`, class invariant) is not proved, the entry contract can never hold, or a `@verified` function has an open check. The default, also for a file outside any package. |
| `strict` | a function is `failed` or `runtime-checked`: every check must be proved, including overflow, division, index and key checks. |
| `off` | never. The command prints `AU5153` to say verification was skipped. |

The nearest `Aura.toml` above the entry file sets the level. A `[verify]`
section that does not parse, or names an unknown key or level, reports
`AU2151`.

**What is verified.** The entry module, and each module of the same package
the program imports, each as the entry of its own run, as `aura verify`
does for a package. A module found through a dependency is not verified;
its own package verifies it. `aura test` verifies the package modules each
test file imports, but not the test file's own functions: a test's
`assert`s are what the test run checks.

**Only what can stop the build is solved.** At level `contracts` the
verifier drops implicit checks after the symbolic run (`Options::
written_only`), so a function with no written check sends no query and
starts no solver. The proof cache keys on the queries, so these answers are
kept apart from those of a full `aura verify` run.

**Stopping.** Each open check prints its own diagnostic (`AU5101`, `AU5102`,
`AU5104` and so on), then `AU5151` names the functions that stopped the
command, says how to see more (`aura verify --report`), and names the two
ways out: prove the check, or mark the function `@trusted("reason")`.
`--no-verify` skips the step for one command and prints `AU5153`.

**Spec lints.** The contract lints of ADR-0231 do not run at level
`contracts`. At `strict` they run as errors and stop the command like an
open check. The build runs only the lints that need no solver
(`Options::solver_lints` is off), so a lint never adds a solver start to a
build; `aura verify` runs them all.

**No solver.** When no solver is found (ADR-0225), the built-in engine
answers alone (`Options::engine_without_solver`). A check it cannot prove
stays a runtime check, the command prints `AU5152` once and goes on.

**Programs the verifier cannot follow.** A program with inline assembly is
not verified at level `contracts`: the command prints `AU5154` and its
checks stay runtime checks. At `strict` the assembly diagnostic `AU4035`
stops the command.

## Consequences

- A contract that does not hold stops the build, with the input that breaks
  it, before the program runs.
- Programs that test a runtime trap on purpose, such as the `run-fail`
  fixtures, are run with `--no-verify`.
- A warm build of the largest example package (`examples/packages/raylib`,
  five modules) spends about 0.35 s in verification.
- Std modules are not verified when a program imports them. Their contracts
  are proved by the stdlib's own runs (ADR-0238).
- `aura test --verify` keeps its meaning: a full `aura verify` of the
  package, every check, before the tests run.

## Diagnostics

| Code | Meaning |
| --- | --- |
| AU2151 | invalid `[verify]` section in `Aura.toml` |
| AU5151 | verification stopped the command |
| AU5152 | no solver found: only the built-in engine proved checks |
| AU5153 | verification skipped (`--no-verify` or level `off`) |
| AU5154 | a program the verifier cannot follow was not verified |
