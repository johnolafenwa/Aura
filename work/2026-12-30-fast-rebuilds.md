# Fast Rebuilds After an Edit

A build after a small edit to `sql_engine` should take under 0.5 s.

## Result

`aura build --dev` rebuilds it in 0.35 s. These are wall-clock medians of two
runs on a shared 4-core Linux container, with Z3 installed:

| `sql_engine` | First build | After an edit |
| --- | ---: | ---: |
| `aura build` in 0.19.0 | 12.1 s | 3.6 s |
| `aura build` now | 11.6 s | 3.0 s |
| `aura build --dev` | 0.38 s | 0.35 s |

The first build of `aura build` spends most of its time proving which checks
it can remove. A development build keeps every check, so it proves only the
written contracts. The 0.38 s leaves out linking the shared runtime, which
takes about 1 s once for each compiler.

The `sql_engine` binary built with `--dev` runs in 0.088 s against
0.045 s for the release binary.

## What Changed

- The analysis that finds list indexes in range took 76% of code
  generation. It copied sets of facts at every instruction. It now numbers
  each fact and shares the sets. Code generation went from 1.1 s to 0.34 s,
  and all 34 cross-language binaries stayed byte-identical.
- `aura build --dev`: [ADR-0330](../architecture_docs/decisions/0330-development-objects.md)
  and [ADR-0331](../architecture_docs/decisions/0331-shared-development-runtime.md).
- `scripts/bench-compile-time.py` measures first builds and rebuilds with
  and without `--dev`, and `npm run check:build-times` checks them.

## Checks

- 1,171 compiler fixtures built with `--dev` print what they should, and so
  do the 34 cross-language programs.
- 435 programs were built with `--dev`, given two more lines at the top,
  and built again. Output, error text and exit code matched a `--debug` build
  of the edited source in every case.

## Left

- The front end and code generation run for the whole program on every build
  and take about 0.25 s of the 0.34 s.
- The showcase programs join the build-time check with `"build_times": true`
  in `benchmarks/cross_language/programs.json`.
