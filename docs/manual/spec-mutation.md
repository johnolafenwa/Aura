# Spec Mutation Testing

Use `aura verify --mutate` to find code changes a function's contract
allows. The command tries one small edit at a time and verifies the changed
function. A survivor shows a behavior the proof did not rule out.

```sh
aura verify --mutate --function magnitude --operators cmp-flip,constant-result src/math.au
```

```aura
def magnitude(x: int64) -> int64:
    requires -100 <= x and x <= 100
    ensures result >= 0
    if x < 0:
        return -x
    return x
```

Replacing a return expression with `0` can survive this contract. The
report shows the edit, its location, and the active `ensures` clauses.

## Run Mutation Testing

Pass a source file, several paths, or a package directory. A directory
uses its `src` directory when present. With no path, use the current
directory. Install a solver as described in
[Verification](/manual/verification).

| Option | Effect |
| --- | --- |
| `--all-functions` | Include functions without contracts. |
| `--function NAME` | Select function names containing `NAME`. |
| `--operators ID,ID` | Select operators from the table below. |
| `--max-mutants N` | Cap the number of edits in the run. |
| `--seed N` | Choose the sample when the cap applies. The default is 0. |
| `--jobs N` | Run up to `N` checks at once. The default is the CPU count. |
| `--timeout MS` | Bound each verification run. The default is 10000 milliseconds. |
| `--format human\|json` | Print findings and a summary or a JSON report of every edit. |
| `--min-score PCT` | Exit with status 1 when the score is below this percentage. |
| `--mutate-tests` | Run the package tests on every survivor in its own temporary copy. |

The command edits function bodies. It leaves clauses, assertions,
decorators, and specification helpers alone. It verifies each edit
independently and disables the proof cache.

| Operator | Edit |
| --- | --- |
| `cmp-flip` | Change a comparison, including to its negation. |
| `off-by-one` | Add or subtract one at an integer literal, range bound, or index. |
| `arith-swap` | Swap addition and subtraction, multiplication and floor division, or `min` and `max`. |
| `boolean` | Swap `and` and `or`, remove `not`, or replace a condition with a boolean constant. |
| `drop-stmt` | Drop an assignment, call, `break`, or `continue`. |
| `swap-operands` | Reverse order-sensitive operands or swap compatible arguments of a direct call. |
| `constant-result` | Replace a return expression with a compatible literal or parameter. |

## Read The Report

| Outcome | Meaning |
| --- | --- |
| Killed | The original function proved and the edit causes a check to fail. |
| Survived | The changed function proves every check. |
| Invalid | The edit produces code that fails to parse or type-check. |
| Undecided | The solver could not prove an obligation, the run timed out, the body is trusted, or the original function already had an open check. |
| Equivalent suspect | The edit survives verification and the package tests pass. It may still change behavior. |

The score is killed divided by killed plus survived. Equivalent suspects
are survivors for scoring. Invalid and undecided edits are excluded. A
run with no scored edits has an undefined score and fails a positive
minimum. JSON reports use a fraction from 0 to 1 for the score and
`null` for an undefined score.

A package test failure on a survivor is recorded separately. It means
the runtime tests observe a failure on code the verifier accepts.

[Design record](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0245-spec-mutation-testing.md)
