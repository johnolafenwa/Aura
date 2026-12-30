# Development Builds

`aura build --dev` rebuilds a program after an edit in a fraction of a
second. [ADR-0330](decisions/0330-development-objects.md) covers the objects
and [ADR-0331](decisions/0331-shared-development-runtime.md) the runtime.

## Steps of a Build

| Thread | Step | Where |
| --- | --- | --- |
| main | prove the program | `verify_gate::verify` |
| compile | check, lower, emit into recorded functions | `emit_host_dev_objects` |
| compile and workers | split, key, compile units without an object | `native_backend_llvm_dev.rs` |
| compile | prepare the shared runtime | `dev_build::prepare_runtime` |
| main | link, once both threads succeed | `dev_build::Program::link` |

## Cache Layout

```text
<cache>/dev/programs/<hash of the source path>/<unit key>.o
<cache>/dev/runtime-<hash of the archive>/libaura_runtime.so
```

A build holds a lock for its program while it reads and writes the objects,
and through the link. Files are written under a private name and renamed.

## What Decides a Key

Everything LLVM lowering reads is in the unit's module. Two rules keep it
that way:

- `KeyWriter::body` destructures the recorded function without `..`.
- A unit is a separate module, so lowering cannot reach a function or a
  constant that the unit did not declare.

## Checks

`npm run check:build-times` builds the marked programs of the cross-language
suite, edits them, builds them again and runs them. It fails when the output
is wrong, when an edit compiles more than four units, or when a rebuild takes
longer than its limit.

## Gaps Left

- The front end and emission run for the whole program on every build.
- A Windows build links the static runtime.
- `aura run --backend direct` and `aura test` do not use development objects.
