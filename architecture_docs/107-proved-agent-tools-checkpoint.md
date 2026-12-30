# Proved Agent Tools

How `examples/agents/proved_tools` turns an agent's code into a tool. The
decision is [ADR-0346](decisions/0346-proved-agent-tools.md), and the sandbox
is [checkpoint 99](99-sandbox-design-checkpoint.md).

## The Path of an Attempt

1. `workshop.open_shop` copies the host's package without `src/tool.au`.
2. `workshop.ask` runs the agent with the request: the host's files, the rules,
   and the last refusal.
3. `gate.runs_on_import` looks at each line that starts at the left margin.
4. `aura verify --deny all --no-lints --format json` proves the package, and
   `workshop.judge` reads the report. Every function of every file must have the
   status `proved`.
5. `aura build` writes the tool. It answers from the proof cache and leaves out
   the checks it proved.

A call starts the tool with the arguments and the path of an answer file. The
tool checks the arguments against the `requires`, runs `checked` with
`sandbox.run`, and writes the answer.

## What Stops What

| Problem | Stopped by |
| --- | --- |
| A wrong answer for some input | the proof of the agent's function |
| A contract that promises too little | the proof of `checked` |
| `@trusted` | the function statuses |
| Code at module level, `extern` | the check of the left margin |
| Arguments outside the `requires` | the host's `answer`, which the proof of the call demands |
| Files, network, other programs | the sandbox |
| Code that never returns | the CPU and time limits |
| A printed answer | the answer file |

## Why the Line Check Is Enough

The lexer has no line continuation and no `;`, so a statement at module level
starts a line at the left margin. Lines end at a line feed. A carriage return is
refused, so that no line is hidden from the check. The check is an allow list:
a new kind of item is refused until it is added.

## Measuring It

`npm run bench:proved-tools` times the proof with an empty and a filled cache,
the build, and one call. `npm run check:proved-tools` runs the same steps in CI
without times. `scripts/bench-compile-time.py` builds the runner itself.

## Gaps Left

- The security review of the sandbox.
- The solver has a time limit and no memory limit while it reads an agent's code.
- Tools that need files or the network. The limits are in the host's file, and
  none of the three examples asks for any.
