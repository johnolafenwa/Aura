# ADR-0222: Report v2, explained checks, and deterministic solver limits

Status: Accepted.

## Context

Phase 1 of the proof-driven plan (checkpoint 70, ADR-0220, ADR-0221) asks
that no check be a silent gap and that a report be something an agent can
act on. Three things stood in the way after ADR-0221:

- A JSON report named a check only by its line and message, which change
  when code above it moves, and gave the counterexample as strings with no
  hint of what to change.
- Z3 ran with a wall-clock `:timeout`. A check near the limit could be
  proved on a fast machine and undecided on a loaded CI runner, so two
  machines could disagree about the same program.
- Nothing tested that every runtime trap the verifier walks past becomes
  an obligation; a lowering change could drop one without any report.

## Decision

**Stable ids.** Each reported check gets an id `AV` + 12 hex digits: the
first six bytes of a SHA-256 of the function name, the kind, the message,
and the check's index among the function's checks with that kind and
message, in source order. Moving code above the check keeps the id; adding
an identical check before it in the same function shifts it, which is the
honest answer for two checks a reader cannot otherwise tell apart.

**Path trace.** The executor records each two-way branch it walks with its
path condition and condition. When a check fails, the verifier asks the
model for both values of each branch recorded before the check and lists,
once per line, the branches the run reaches and whether their condition
held. Branches on the function's header line are ones the compiler adds
for its contract and are left out.

**Fix category.** A check that is not proved gets one of
`strengthen-requires`, `add-loop-invariant`, `strengthen-callee-ensures`
(with the callee), `establish-callee-requires`, `fix-contract`,
`not-modeled`, `split-or-narrow`, or `write-body`. It is read off the
status and kind of the check and off where the symbols of its goal and
path condition come from: a value a loop havocs, or the result of a
call. It is a guide, not a proof that the change suffices.

**JSON schema 2.** `aura verify --format json` writes `schema_version` 2.
Each obligation gains `id`, `path` and `fix`; a failed check's `detail`
lists each input with `name`, `text`, `type` (`int`, `bool`, `float`,
`other`) and `value` typed as JSON (an integer beyond 64 bits stays a
string). Per ADR-0057 there is no schema-1 mode; readers such as the Codex
evaluation accept both versions.

**`--explain <id>`** prints one check: its source line, status,
counterexample, path and fix. With `--format json` it prints that check's
entry. An unknown id exits 2. `--report` lists the ids of the open checks.

**Deterministic limits.** With Z3 every check runs under `:rlimit` =
4,000 units per millisecond of `--timeout` (measured at 4 to 7 million
units a second on the CI machines), with `smt.random_seed` and
`sat.random_seed` fixed at 0. The wall-clock `:timeout` stays at twice the
limit as a backstop, and the watchdog waits for that. Some bit-vector
queries barely move the resource count; with a six-times clock they grew
until Z3 ran out of memory, so the clock stays short and still decides
those queries. The units per
millisecond are part of the proof cache key. cvc5 keeps its wall-clock
limit.

**Trap coverage invariant.** A test walks every single-file fixture in
`check-pass` and `run-pass` and fails if a block the verifier reaches holds
a trapping arithmetic operation or a failed `assert`, `ensures`,
`invariant` or `decreases` with no obligation on its line. A `requires`
checked on entry is exempt: its obligation is at each call.

## Consequences

- Status is the same on any machine with the same Z3 version. When a check
  still open after the first second is raced in two fresh processes, the
  status agrees but the counterexample may come from either process.
- A JSON consumer must read `schema_version` 2 and the new fields.
- Decorated functions still lose their contract at calls (the `AU5104`
  case); keeping it is the last phase 1 item and gets its own change.
