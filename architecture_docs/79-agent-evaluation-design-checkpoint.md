# Checkpoint 79: Agent Evaluation

## Interface

`scripts/agent-eval.py run` stages a shared task specification, the mode
instructions, and a signature in a fresh directory for each attempt. An
adapter is a JSON command and can report turns and tokens. The harness owns
the hidden test vectors, launches the submission with a wall-clock budget,
and records results in JSON Lines. Aura proof mode also reads the public
JSON report from `aura verify`, accepting schema versions 1 and 2.
`scripts/agent-eval.py report` aggregates attempts by mode.

Each task specifies a callable and language-neutral input and output values.
The reference adapter copies the matching solution. The seeded-bug adapter
supplies a wrong solution and lets CI check whether any vector catches it.

## Error Cases

Malformed task or adapter data fails the run. A missing solution, failed
build, timeout, or invalid result is recorded with the attempt. Infrastructure
failures fail validation separately from wrong answers. Unknown proof
statuses count as open checks.

## Scope

CI runs references and seeded bugs locally. Real agent trials use the same
harness and require locally configured credentials. The suite measures the
specified tasks and the supplied hidden vectors. Its results do not establish
correctness outside those tests.
