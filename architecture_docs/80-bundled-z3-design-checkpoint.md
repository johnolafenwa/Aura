# Bundled Z3 Design Checkpoint

Each CLI release job runs the same hash-checked wheel installer as CI in
a fresh directory on the target machine. Package the standalone solver
and its notice in `bin/solver`. Windows also needs the Visual C++ runtime
DLLs. Ship no Python environment. Keep the solver out of target packs,
which supply link inputs for the target and never run the verifier.

Packaging removes the temporary wheel installation before the archive
smoke test runs. The test clears the solver override and library search
paths. It runs both the version check and the proof with an empty `PATH`.
Strict verification requires every check to be proved with the built-in
engine and cache off.

On Linux and macOS, the release job checks the copied solver against the
same system library list as the CLI. Both Linux builds use the system C,
C++ and GCC runtimes. Both macOS builds load only `/usr/lib/libc++.1.dylib`
and `/usr/lib/libSystem.B.dylib`.

## Archive Size

Measured the compressed increase from adding the solver directory to
an empty `bin` directory, using `tar -czf` on Linux for tarballs and
`python3 -m zipfile -c` for Windows. Each measurement uses the matching
SHA-256-checked 5.3.3.0 wheel and the notice. Compression across file
boundaries and archive headers can shift the final release sizes.

| Platform | Increase |
| --- | ---: |
| Linux x86-64 | 12.08 MiB |
| Linux arm64 | 10.22 MiB |
| macOS x86-64 | 12.53 MiB |
| macOS arm64 | 11.43 MiB |
| Windows x86-64 | 8.07 MiB |

The standalone executables link Z3 statically. Windows imports
`msvcp140.dll`, `vcruntime140.dll` and `vcruntime140_1.dll` from the
wheel. The shared Z3 libraries serve the Python bindings only.
The MIT notice comes from `core/LICENSE.txt` in the 5.3.3.0 source
distribution.
