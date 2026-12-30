# Proved Agent Tools

## Goal

Run a function that an agent wrote, once Aura has proved it against a contract
the agent cannot change, in the sandbox of ADR-0315. It is the headline example
for 0.20.

## What was built

- `examples/agents/proved_tools`: the runner and three tools, in Aura, all
  proved at `strict` (ADR-0346, checkpoint 107).
- `crates/aura/tests/proved_tools.rs`: the recorded demo is pinned, ten ways
  around the proof are refused, and a refusal reaches the agent.
- `npm run bench:proved-tools` and `npm run check:proved-tools`. The check is in
  the repository gate. `scripts/bench-compile-time.py` builds the runner too.

## Found on the way

- Fixed: the proof of a loop that used an `opaque spec def` could stop with
  `AU5103`. The encoding took the spec's name for a value made on each pass, and
  the solver refused the query. It could not lead to a false proof.
- Open: a condition cannot call a `spec def` method on, or with, a quantified
  variable's element. `forall(x in xs, x.ok())` gives `AU2001: unknown name`.
- `aura verify` exits with 0 when a function is `@trusted`. That is documented,
  and a caller that needs a proof has to read `function_statuses`.
- A module binding such as `x = fs.read_to_string(...)` runs when a program that
  imports the module starts, also when it uses that module only in
  `sandbox.run`. The manual page of the sandbox now says so.

## Verification

- 518 verifier tests, `proved_tools` on Linux, and the documentation examples.
- The three tools were measured with a release build. The times are in the
  example's README.

## Left to do

- A run with a live model. The Claude command line was not signed in on the
  machine this was built on, so only recorded attempts were used.
- macOS runs in CI only.
- The sandbox's security review.
