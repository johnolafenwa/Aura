# Data Format Contracts

## Goal

State facts about JSON, regex, HTTP, CSV, YAML, XML and TOML calls that
a caller can use and the runtime can check.

## Changes

- Expose the CSV byte limit and check it on return. Read the limit outside
  the writer's loops.
- State both bounds on the HTTP pool size and the exact rule for
  `Response.ok()`.
- Check that the empty document is valid TOML. Check regex counts, split
  results and packed offsets at the host boundary.
- Test caller proofs and a deliberately false promise in a trusted caller
  of each changed module. The negative tests call the real functions.
  The proof tests for private regex searches use the declarations with
  trusted stub bodies.

## Verification

Before the change, the CSV caller failed with AU2001. The HTTP and regex
callers failed with AU5101. The JSON and TOML callers reported AU5104.
The compiler's contract checker rejected the raw XML declaration with
AU2001 and the YAML result predicate with AU2048.

The HTTP module and the example in the Verification chapter passed.
The first module run over CSV exposed generated assertions on nested
owned patterns. Checking the result tag and its payload separately
cleared both. The staged source reports 12 proved, five runtime-checked
and zero failed functions. The runtime still checks unmodeled file reads,
text decoding and arithmetic in the record loops.

Three alternating benchmark runs are in checkpoint 84. The trial
JSON boolean clause reported AU5101 for an imported enum variant.
A file named `json.au` failed with AU4001 even without importing JSON.
The compiler lowered the variant name as a member of the entry module.
The JSON clause is omitted. The regression test exercises an entry file
with each format module name.

## Follow-Up

[Checkpoint 84](../architecture_docs/84-http-csv-checkpoint.md#data-format-contracts)
records the JSON wrapper failures, the missing XML type import, the YAML
predicate and the contracts needed on the public regex methods.
CSV is entirely Aura source.
