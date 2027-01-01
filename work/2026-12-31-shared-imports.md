# Shared Imports

Checking and building took time and memory for each import path of a program.
They now follow the number of modules. See
[ADR-0332](../architecture_docs/decisions/0332-importers-share-a-module.md).

## Measurements

On a shared four-core x86-64 Linux host, with Z3 for the full builds.

`aura check`:

| Program | Lines | Before | After |
|---|---:|---:|---:|
| `columnar_pipeline` | 6,626 | 18.4 s, 1,548 MB | 0.87 s, 109 MB |
| `sql_database` | 7,225 | 35.5 s, 3,231 MB | 1.17 s, 116 MB |
| 15 modules, each importing the three before | 157 | 8.2 s | 0.05 s |
| 16 modules, each importing the five before | 1,400 | stopped at 13.6 GB | 0.11 s, 39 MB |

`llm_server`, `autograd_compiler`, `model_converter` and `vector_database` now check
in 0.9 to 1.4 s with 119 to 176 MB.

First `aura build` with proofs:

| Program | Before | After |
|---|---:|---:|
| `columnar_pipeline` | 91.2 s, 2,062 MB | 35.0 s, 773 MB |
| `sql_database` | 158.5 s, 3,823 MB | 31.0 s, 894 MB |

The built files are identical before and after.

## What Was Slow

- Each import copied the namespaces of everything the module imports. The copies were
  made again for the module registry, for each checking pass and for each kept program.
- Searches for a module or a type walked every import path.
- Lookups of narrowed reads searched the whole import graph for each read.
- Each compiled function declared every function of the program.

## Compared With the Compiler Before

- `aura check` gives the same output and exit code for all 3,467 fixtures, examples and
  benchmark programs.
- 289 of them, one in twelve, build to identical files.

## Left

- `aura check` loads the program twice, once to collect diagnostics and once to check
  it. A build loads it a third time to prove it.
- Most of a build is now LLVM and the solver.
