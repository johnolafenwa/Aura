# Agent Evaluation

This suite compares agents writing contract-first Aura, plain Aura, and
Python. Each mode gets the same task text and an equivalent signature.
The harness scores every submission against the same hidden vectors.

## Run A Comparison

Install Aura and the solver described in [Verification](../../docs/manual/verification.md).
Install and authenticate the agent CLI you want to measure. Run these from
the repository root with the same adapter, task selection, and repeats.

```sh
python3 scripts/agent-eval.py run --agent claude --mode aura-proof --repeats 5 --out /tmp/aura-trial
python3 scripts/agent-eval.py run --agent claude --mode aura-plain --repeats 5 --out /tmp/aura-trial
python3 scripts/agent-eval.py run --agent claude --mode python --repeats 5 --out /tmp/aura-trial
python3 scripts/agent-eval.py report /tmp/aura-trial
```

Use `--tasks 'binary-*'` to select a subset and `--jobs 4` to run attempts
in parallel. Quote the pattern to keep the shell from expanding it. Set
`--timeout` in seconds to bound each adapter, test run, and verification
run. The default is 120 seconds. Use `--aura` or `AURA_BIN` to select a
different Aura binary.

Each attempt starts in a fresh directory containing the prompt and the
signature. The agent writes `solution.au` or `solution.py`. The harness
appends the results to `results.jsonl`. Use a fresh output directory for
each comparison. The report prints per-mode means and 95% confidence
intervals and writes the same table to `report.md`.

A failing vector after a successful adapter exit counts as a bug that
reached the tests. The harness records verification results for proof mode
and takes agent turns and token counts from the adapter when available.
If the adapter omits turns, the harness counts calls to `aura verify` and
`aura test` through its executable wrapper. Agent wall time excludes
grading. Test and verification errors appear in each attempt's result.

## Tasks And Adapters

Each task stores one specification, two signatures, and the function's
name and types in `task.json`. A vector supplies an array of positional
arguments as `input` and an `expected` JSON value or `"error": true`.
Lists and tuples both use JSON arrays. Error vectors accept an Aura trap
or Python exception from the target function. Tasks can also define an
ordinary return value for an expected error case.

The harness runs submission code locally. Use a disposable environment
appropriate for the agent and code you intend to run. Treat the vectors,
references, and seeded bugs as grading data. Keep this repository out of
the agent's working environment for an actual comparison.

`adapters/` contains command templates for Claude Code and Codex CLI.
Templates are argument arrays and run directly. Use `{workdir}`,
`{prompt_file}`, and `{solution}` as placeholders. Set `prompt_stdin` to
send the prompt contents as standard input. The optional metrics section
names JSON fields for turns and tokens or reads Codex JSON Lines events.

Continuous integration runs the offline `reference` adapter for all three
modes. It requires every vector to pass and every proof reference to
verify. CI also runs each `seeded-bug` Python submission and requires at
least one vector to fail per seed. You can run the same checks with a local
Aura build.

```sh
export AURA_BIN="$PWD/target/debug/aura"
for mode in aura-proof aura-plain python; do
  python3 scripts/agent-eval.py run --agent reference --mode "$mode" --out /tmp/aura-corpus
done
python3 scripts/agent-eval.py run --agent seeded-bug --mode python --out /tmp/aura-corpus
```
