# Proved Agent Tools

An agent writes a function. Aura proves that it meets a contract you wrote,
and only then builds it. Each call runs in a [sandbox](../../../docs/manual/sandbox.md)
with limits you chose.

```text
tool refund
  attempt 1: refused
    tool.au:4: cannot prove `ensures` clause `0 <= result and result <= paid - refunded and ...`
```

The proof and the sandbox answer different questions, so the runner needs
both. The proof says that a returned answer meets the contract for every
input. The sandbox limits what the code can touch, and stops code that never
returns.

## Run It

The demo replays recorded attempts, so it needs no model and no network. It
needs Z3 on `PATH`, and Linux or macOS. From the repository root:

```bash
cargo build -p aura
export AURA_BIN="$PWD/target/debug/aura"
$AURA_BIN run examples/agents/proved_tools/src/main.au -- \
  demo examples/agents/proved_tools /tmp/proved-tools
```

It prints `stdout.txt`. The directory must not exist yet.

To let an agent write the code, give `make` a tool, a new directory, and a
command. The runner adds the request as the last argument, and the command
prints the module:

```bash
$AURA_BIN build -o proved_tools examples/agents/proved_tools/src/main.au
./proved_tools make examples/agents/proved_tools/tools/refund /tmp/refund \
  claude -p --tools "" --
./proved_tools call /tmp/refund '{"paid": 5000, "refunded": 1500, "requested": 5000}'
```

A refused attempt goes back to the agent with the reason and inputs that show
the problem. The agent gets five attempts.

## The Tools

| Tool | What the contract says |
| --- | --- |
| `free_slot` | The slot lies inside the day, overlaps no meeting, and no earlier slot is free. `-1` means that there is none. |
| `refund` | Never more than is left of the payment or than was asked for, and never less than it could be. |
| `preview` | Fits the limit, and is the start of the text word for word. |

A tool is a package with two parts:

- `src/main.au`, and `src/spec.au` when it has one, belong to you. `checked`
  holds the contract and calls the agent's function. `answer` checks the
  arguments that come from the model and names the sandbox limits.
- `src/tool.au` belongs to the agent. The one in the repository is an accepted
  attempt.

The agent writes contracts for its own functions. They cannot weaken yours,
because the verifier has to prove `checked` from them.

## What Is Refused

| Code that | Why |
| --- | --- |
| Breaks the contract for some input | The proof of the agent's function fails. |
| States an easier contract | The proof of `checked` fails. |
| Marks a function `@trusted` | Nothing proves a trusted function, so the runner accepts only functions that are proved. |
| Binds a value outside a function, or declares an `extern` function | A module binding runs when the program starts, outside the sandbox. An `extern` contract is a promise that nothing checks. |

`src/gate.au` holds these decisions. It is proved too, as is the rest of the
runner.

The answer of a call goes through a file that the sandbox cannot write. Text
that the tool prints is shown apart and never passes for an answer.

## What It Costs

`npm run bench:proved-tools` measures each step. These are medians on a Linux
x86-64 container with 4 vCPUs, on 30 December 2026:

| Tool | Prove | Prove again | Build | Call |
| --- | ---: | ---: | ---: | ---: |
| `free_slot` | 1.85 s | 0.63 s | 4.37 s | 8.3 ms |
| `refund` | 0.28 s | 0.26 s | 2.12 s | 5.5 ms |
| `preview` | 0.27 s | 0.24 s | 2.01 s | 5.6 ms |

"Prove" starts with an empty proof cache. "Call" is the whole call: starting
the tool, starting the sandbox, and writing the answer.

## Limits

- The sandbox is new. It has had one security review. Do not use this as the
  only thing between hostile code and your machine.
- `aura verify` and `aura build` read the agent's code outside the sandbox.
  They do not run it.
- The proof covers the returned value. It does not say that the code ends, or
  what it prints. The demo shows both: `preview` prints, and it never returns
  for an empty text until the CPU limit stops it.
- The contract is yours to get right. Code can only be as good as what
  `checked` asks for.
