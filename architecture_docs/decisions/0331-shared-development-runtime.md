# ADR-0331: Development builds share a linked runtime and prove in parallel

Status: Accepted.

## Context

With reused objects, linking became the longest step of a rebuild. The
static runtime archive is 99 MB, and linking a program with it takes 130 to
500 ms, depending on the linker. Verification with a full proof cache takes
another 0.16 s before compiling starts.

## Decision

- On Linux and macOS `aura build --dev` links the whole runtime archive once,
  as a shared library in Aura's cache directory. Its name is the digest of
  the archive and its link arguments. Programs link against that file, which
  takes 25 to 45 ms.
- A development binary names the shared runtime by its absolute path. It runs
  on the machine that built it, while the cache keeps the file. A runtime
  that no build used for 30 days is removed.
- On Windows a development build links the static archive.
- A development build proves and compiles the program at the same time. The
  link waits for the proofs, so a program that fails verification produces no
  binary, as in every other build.
- On Linux the shared library is linked with `-Bsymbolic`, so the runtime
  calls its own functions whatever a program or a C library defines.

## Consequences

- A development binary cannot be copied to another machine. The manual says
  to use `aura build` for that.
- The first development build with a new compiler also links the shared
  runtime, about one second.
- The shared runtime takes about 40 MB of the cache.

## Alternatives

- **Require lld or mold.** They cut the static link to about 130 ms and add a
  dependency that a release archive does not have.
- **Copy the shared runtime beside the binary.** Each build would write 40 MB,
  and the binary would still not be one file.
