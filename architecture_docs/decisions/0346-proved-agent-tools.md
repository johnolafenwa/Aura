# ADR-0346: An agent's code is proved against a contract it cannot change

Status: Accepted.

## Context

An agent can write a function and its contract, and `aura verify` can prove
that they agree. That says little to the person who asked for the function,
since the agent chose both. `sandbox.run` limits what code can do and says
nothing about its answers.

## Decision

`examples/agents/proved_tools` runs a function an agent wrote under these rules.

- **The host owns the contract.** A host function `checked` states it and calls
  the agent's function. The verifier proves `checked` from what the agent's
  function promises, so a promise that is too weak fails there. No text of the
  two contracts is compared.
- **Every function must have the status `proved`.** `aura verify` exits with 0
  when a function is `@trusted`, so the runner reads the statuses in the report.
- **Nothing may stand at module level but imports, functions, classes and
  enums.** A module binding is computed when the program starts, in the
  process that calls `sandbox.run`. The verifier does not object to one. An
  `extern` function is refused by the same rule, since its contract is taken on
  trust. The compiler refuses `extern` as well, because the package does not
  opt in to C code.
- **A call is `sandbox.run` on `checked`.** The proof covers returned values
  only. Code that never returns is stopped by the CPU and time limits.
- **The answer goes through a file.** The host writes it after `sandbox.run`
  returns, to a path the sandbox cannot write. Text the tool prints is kept
  apart.
- **It is an example, written in Aura, and not a command.** It uses `process`,
  `sandbox` and the JSON report. The decisions are in one module that is proved
  itself.

## Alternatives

- **Compare the agent's contract with the host's.** Equal text is too strict,
  and anything looser needs the prover, which `checked` already uses.
- **`aura run --sandbox` for the whole program.** Module bindings would run
  inside. But the answer would be text on standard output, which the agent's
  code can write too.
- **Refuse `@trusted` by searching the source.** The report already says it, for
  methods too.
- **An `aura tool` command.** The shape of a tool package is not settled. An
  example can change freely.

## Consequences

- A contract that asks for too little lets poor code through. That is the
  host's part to get right.
- `aura verify` and `aura build` read the agent's code outside the sandbox.
- The sandbox is new and has had one security review, so the example says not to
  make it the only thing between hostile code and the machine.
