# ADR-0330: Development builds keep the objects an edit does not change

Status: Accepted.

## Context

A build after a small edit did all the work of a first build. For the
460-line `sql_engine` that took 3.6 s on a 4-core machine: 0.2 s to prove
it from the proof cache, 0.2 s to check and lower it, 1.1 s to emit code,
1.5 s in LLVM, and 0.6 s to link. The goal is under 0.5 s, so a person or an
agent can edit and run without waiting.

The LLVM units of ADR-0116 cannot be reused. They split a program by weight,
so an edit moves functions between units, and each unit names functions and
data by their position in the program.

## Decision

`aura build --dev` builds a program for quick rebuilds.

**Units by name.** A function belongs to the unit that the hash of its symbol
picks. The number of units is a power of two, one for about 1,500 recorded
instructions, up to 1,024. An added function does not move the others until
the program doubles in size. One more unit holds all the data.

**A key covers all of the unit's input.** Each unit becomes a module of its
own. It declares only what it refers to, numbered in the order it refers to
it. The key is a SHA-256 of that whole module, the compiler's identity, the
target triple, the CPU and its features. The code that writes the key names
every field of the recorded function, so a new field does not compile until
someone decides whether it belongs in the key.

**Symbols and lines that stay.** A constant's symbol is a hash of its bytes,
and a frame descriptor's symbol comes from its function. A development build
does not write source lines into code. It adds an offset to the line in the
function's frame descriptor, which is data. An added line changes the data
unit and no function below it.

**Objects in the cache.** The objects of a program are in Aura's cache
directory, under the hash of the source path. Only the objects of the last
build are kept, and those of a program not built for 30 days are removed. A
unit whose key has an object is not compiled.

**The same program.** The build keeps every run-time check and does not
optimize. It has `build.debug` true, as a debug build does. Analyses that only make
optimized code faster are skipped.

`--dev` is refused with `--debug`, `--lib`, `--target`, `--freestanding` and
`--remove-proved-checks`.

## Consequences

- An edit in one function of `sql_engine` compiles its unit, the data, and
  the entry point's unit, which names the program's embedded source.
- Parsing, checking, lowering and emission still run for the whole program.
  They take about 0.25 s for `sql_engine` and set the floor.
- A development binary runs about half as fast as a release binary on
  `sql_engine`.
- Release builds also use the stable symbols. Their code does not change.

## Alternatives

- **Hash the source of each function.** The key would have to follow every
  type, signature and constant the function uses. The recorded module already
  states them.
- **Interpret the edited program.** `aura run` does. It does not produce a
  binary, and it is much slower for programs that compute.
- **Make every build incremental.** LLVM's optimizer reads across functions,
  so a release object depends on more than its own functions.
