# ADR-0205: A hosted program builds as a C library

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0094 (freestanding objects and `export "C"`), ADR-0080 (C callbacks)
- Design checkpoint: [C Libraries](../62-c-library-design-checkpoint.md)

## Context

`export "C" def` defined a C entry only in a freestanding object, which
has no runtime: no text, collections, tasks or I/O. A hosted program could
only be an executable with a `main`. So Aura code could not be dropped
into an existing C, C++ or Python codebase.

The hosted runtime assumes every piece of Aura code runs inside a task on
a scheduler worker: the frame stack, the ownership ledger, cancellation,
and the stack limit all hang off the running task. A C thread that calls
into a library is none of those.

## Decision

- **`aura build --lib -o <path>`** builds the program as a library. The
  output's extension picks the kind: `.so`, `.dylib`, `.dll` for shared,
  `.a`, `.lib` for static. A C header is written beside it, or at
  `--header`.
- **Each export gets a C entry.** It reuses the code of a C callback
  entry: arguments go into a frame as Aura words, a generated body calls
  the function and leaves the results in the frame. `str` parameters are
  copied from `const char *`. A `str` result becomes a `char *` copy made
  in the task, which C frees with `<name>_free`.
- **Each call runs as a task on workers the library owns.** The first
  call, or `<name>_init`, starts a worker coordinator whose root task ends
  at once and whose workers keep running (`serves_library`) until
  `<name>_shutdown`. The entry hands the frame and body to
  `aura_direct_library_call`, which places a task on an idle worker that
  is still awake when there is one, then spins for 50 microseconds and
  sleeps on a condition variable until the task ends. So every runtime
  feature works in a call, including tasks, sleep and I/O, and any C
  thread may call at any time.
- **A trap never reaches C.** The task fails as a task does. The entry
  returns a zero result, and a thread-local `<name>_last_error` holds the
  rendered diagnostic.
- **A call from a thread that already runs a task runs inline** under the
  callback guard, so Aura that calls C that calls back into the library
  does not wait on its own worker.
- **The setup a `main` does runs once, before the first call**: program
  text for diagnostics, layout fingerprints, frame descriptors, record
  layouts, display functions.
- **A shared library exports only the entries and the four library
  functions**: a version script and `-Bsymbolic` on Linux, an exported
  symbols list on macOS, `/EXPORT` on Windows. Two Aura libraries load
  into one process, each with its own runtime.
- **A static library holds every runtime member**, merged with `ar -M`,
  `libtool -static`, or `lib.exe`, and the header names the system
  libraries to link.
- **`AU2098`** reports a program that cannot be a library: no export,
  top-level statements, a duplicate or clashing symbol, an export named
  `aura_*`, or a `--name` that is not a C identifier. A freestanding
  export that passes text is `AU2052`.

## Consequences

- A call costs a cross-thread handoff: about 3 microseconds on a cloud
  Linux machine. Calls are for pieces of work, not single numbers.
- Lists, dictionaries, classes and closures do not cross the boundary.
- `--target`, `--debug`, and generated language bindings are not part of
  this decision.
- The runtime does not restart after `<name>_shutdown`.
