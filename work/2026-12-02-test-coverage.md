# Aura Test Coverage

## Goal

Add opt-in line and branch coverage to `aura test`. Preserve normal test
behavior and keep probes out of compiled programs when coverage is disabled.
Report coverage as file totals, HTML, and LCOV.

## Work Completed

Checkpoint 51 and ADR-0181 define the CLI and the coverage denominator. The
coverage pass adds probes to statement markers and branch edges. The runtime
collects hits independently of Aura stdout and user metrics. The CLI reports
hits from setup, cases, teardown, and registration using the existing test
execution path. The maintained package example exercises both outcomes of a
function from an imported module.

The interpreter lookup supplies metadata for the coverage probe. The native
host inventory stays limited to native exports. The pass preserves exhaustive
enum-match fall-through links and derives their counts from the later
outcomes of the same chain.

## Verification

- The new command test was added before the implementation. The original CLI
  rejects `--coverage` with exit status 2.
- `python3 -m unittest scripts/test_bench_binary_size.py` passes all 8 tests.
- `npm run check:format`, `npm run check:audit`, and
  `npm run check:doc-examples` pass. The documentation gate checks 1,230 blocks.
- With coverage disabled, the example test suite's stdout and stderr match
  the original CLI byte for byte. It creates no coverage report. The normal
  hello-world MIR also matches byte for byte.
- An isolated MIR run exercises conditional and short-circuit branches,
  natural range exits, `break`, and task execution with probes. The counter
  unit test passes for concurrent hits, expired sessions, and invalid tokens.
- `cargo test -p aura --test coverage_command` passes all three cases. It
  checks line and branch totals, output formats, worker tasks, dependency
  exclusion, use with a failing test, and option errors.
- All five compiler coverage tests pass, including borrowed enum matches
  and fall-through counts across multiple arms. Both host inventory tests
  pass with the interpreter probe registered separately.
- Release binary and operation checks, the full compiler suite, and hosted
  checks are pending.

## Follow-Up

The interpreter run uses `mir::lower_with_source_locations`. To use implicit
MIR directly, expose a `lower_implicit_with_source_locations` wrapper beside
that function in `crates/aura-compiler/src/mir.rs`. The wrapper should set and
restore `SOURCE_LOCATIONS` around `lower_implicit`. Emit decision spans in
`lower_condition_branch` and the loop and match lowerers if a later pass
needs each outcome anchored to its specific expression.

Native coverage needs a way to run one named test entry, preserve setup and
teardown isolation, and retrieve counters even on a test failure. When that
transport is available, add its wrapper to the `host_builtin_entries!` table
in `crates/aura-runtime/src/native_runtime.rs` and use the existing host
builtin dispatch for native lowering. These shared compiler and runtime files
are under separate ownership.
