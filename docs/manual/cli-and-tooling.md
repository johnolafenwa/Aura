# CLI And Tooling

The `aura` command checks, runs, builds, and inspects Aura programs. It also
serves the editor tooling. This page lists each command and flag, its output,
its exit status, and the native build cache behind `run` and `build`.

In a repository checkout, run commands through Cargo:

```bash
cargo run -p aura -- check examples/classes/point_distance.au
```

In an installed environment, drop the Cargo prefix. The command shape is the
same:

```bash
aura check app.au
```

## Commands

| Command | Purpose |
| --- | --- |
| `aura check file.au` | Parse and type-check without executing. |
| `aura check --fix file.au` | Apply automatic edits and check the result again. |
| `aura run file.au` | Execute through the MIR runtime, which is the default backend. |
| `aura run --backend mir\|direct\|auto file.au` | Choose the execution backend explicitly. |
| `aura run file.au -- args...` | Execute with program arguments available through `sys.args()`. |
| `aura run --sandbox [limits] file.au` | Run the program in a process that can use only what the limits allow, such as `--memory 512MB`, `--wall 30s` and `--read data`. The build uses no network, C libraries need `--allow-ffi`, and access that the package asks for needs `--package-grants`. See [A Whole Program](/manual/sandbox#a-whole-program). |
| `aura build -o path file.au` | Verify, then build a native binary without the bounds, overflow, divisor, and `assert` checks that are proved never to fail. See [Verification](/manual/verification#trust). |
| `aura build --no-verify -o path file.au` | Build without verifying first; `aura run` and `aura test` take `--no-verify` too. See [Verification in Every Build](/manual/verification#verification-in-every-build). |
| `aura build --no-rpath -o path file.au` | Build a native binary without embedding `library_paths` as run-time search paths. |
| `aura build --dev -o path file.au` | Build an unoptimized native binary, and rebuild it quickly after an edit. See [Development Builds](#development-builds). |
| `aura build --debug -o path file.au` | Build an unoptimized native binary with debug information, for a debugger. |
| `aura build --keep-proved-checks -o path file.au` | Build a native binary that keeps every check, proved or not. |
| `aura build --remove-proved-checks -o path file.au` | Spend as long as `aura verify` does on finding checks to remove. Also removes checks with `--no-verify` or `--freestanding`. |
| `python3 scripts/proved-check-diff.py --sample` | From the source tree, [compare check removal](/manual/verification#comparing-check-removal) with checked native and MIR runs. |
| `aura build --lib [--name c_name] [--header path.h] -o path file.au` | Build a shared (`.so`, `.dylib`, `.dll`) or static (`.a`, `.lib`) C library of the program's `export "C"` functions, and write its C header. See [C Libraries](/manual/c-libraries). |
| `aura build --freestanding [--target name] [--kernel] -o path.o file.au` | Write one relocatable object with no dependency on the Aura runtime or an operating system. See [Freestanding Builds](/manual/freestanding). |
| `aura check --freestanding [--target name] [--kernel] file.au` | Type-check, then report what a freestanding build cannot compile. |
| `aura build --target wasm32-wasip1 file.au` | Build a [WebAssembly command](/manual/webassembly#run-a-command) for Wasmtime. |
| `aura build --target wasm32-unknown-unknown --lib file.au` | Build a [WebAssembly library](/manual/webassembly#call-a-library) with named exports and linear memory. |
| `aura build --target name -o path file.au` | Build a native binary for another Linux machine. See [Building for Another Machine](#building-for-another-machine). |
| `aura build --target-cpu native -o path file.au` | Build a native binary for the instruction set of this machine's CPU. See [Target CPU](#target-cpu). |
| `aura --offline <command> ...` | Run a package-aware command without network git access. `AURA_OFFLINE=1` sets the same mode. |
| `aura ast file.au` | Print the syntax tree. |
| `aura ast-json file.au` | Print syntax tree JSON. |
| `aura mir file.au` | Print lowered MIR. |
| `aura analyze file.au` | Emit diagnostics, symbols, hover data, and definition data. |
| `aura complete --line N --character C --trigger . file.au` | Emit completion items. |
| `aura deps update [name]` | Refresh all git dependencies or one named dependency. |
| `aura new path` | Create `Aura.toml` and `src/main.au` without overwriting an existing path. The manifest sets the [`strict` verification level](/manual/verification#verification-in-every-build). |
| `aura fmt [--check] [paths...]` | Format Aura source files in place, or report files that would change. |
| `aura fmt --stdin [--check]` | Format standard input to standard output. |
| `aura lint [--fix] [--format json] [--allow rule] [--warn rule] [--deny rule] [paths...]` | Report code that checks but is probably wrong or dead, such as unused imports and unreachable statements. `--fix` applies the safe edits. See [Linting](#linting). |
| `aura lint --rules` | List the lint rules with their codes and default levels. |
| `aura repl [--load file.au]` | Start an interactive session that checks and runs each input. See [REPL](#repl). |
| `aura doc [--out DIR] [--json] [paths...]` | Check each source and write one API page per module, in Markdown or JSON. See [Docstrings And API Docs](/manual/docstrings#generated-api-docs). |
| `aura doc --html DIR [paths...]` | [Write a static HTML API site](#html-api-docs). |
| `aura test [-k substring] [--format json] [--timeout-ms N] [--verify] [paths...]` | Discover package-aware `.au` tests, select canonical case names, and report one result per case. Defaults to `tests/` and a 30-second per-case timeout. `--verify` proves the package's checks first. |
| `aura test --contracts [--seed N] [--cases N] [--timeout ms] [--format json] [paths...]` | Run calls generated from contracts. See [Testing Contracts](/manual/verification#testing-contracts). |
| `aura test --coverage [--coverage-lcov path] [--coverage-html dir] [paths...]` | Report line and branch coverage and write an HTML report. |
| `aura bench [-k substring] [--json] [--save name] [--compare name] [--fail-threshold percent] [paths...]` | Measure module-level benchmarks in a native release build. Defaults to `tests/`. |
| `aura verify [--freestanding [--target name] [--kernel]] [--solver PATH] [--timeout MS] [--function NAME] [--deny CLASS] [--report] [--explain ID] [--cross-check] [--cross-solver PATH] [--stability] [--no-cache] [--format json] [--std MODULE] [paths...]` | Prove with an SMT solver that the program's contracts, arithmetic, and list indexes cannot fail, and give each function a status: proved, runtime-checked, trusted, or failed. One file is verified alone. A directory, several files, or no path verifies every module of the package. `--std` verifies a standard library module. See [Verification](/manual/verification). |
| `aura verify --engine off file.au` | Send every proof query to the solver. CLI archives include [Z3](/manual/verification#bundled-solver). |
| `aura verify --std http --report` | Check the [library contracts](/manual/library-contracts) in the HTTP module. Use `--std csv` for the CSV module. |
| `aura verify --mutate [options] [paths...]` | Change one part of a function body at a time and report which edits still verify. See [Spec Mutation Testing](/manual/spec-mutation). |
| `aura upgrade` | Download and run the verified installer to replace the compiler and bundled runtime with the latest published release. When Homebrew, apt or Chocolatey installed Aura, print that package manager's upgrade command. |
| `aura lsp` | Run the persistent JSON-lines compiler service used by the language server. |
| `aura help` / `aura --help` | Print usage. |
| `aura version` / `aura --version` | Print the build channel and 12-hex-digit source commit. Release archives print `aura 0.19.0-preview (0123456789ab)`. Source builds print `aura 0.19.0-dev (0123456789ab)`. |

MIR is Aura's mid-level intermediate representation. The editor query
commands `signature-help`, `references`, `prepare-rename`, and `rename` are
described in [Signature Help, References, And Rename](#signature-help-references-and-rename).

## Checking

`check` validates syntax, types, imports, ownership and package resolution.
It reports independent errors in file and position order.

```bash
aura check --max-errors 10 app.au
aura check --format json app.au
aura check --fix app.au
aura check --deny-warnings app.au
```

| Option | Commands | Effect |
| --- | --- | --- |
| `--max-errors N` | `check`, `run`, `build` | Report up to `N` source errors. Use a positive integer. The default is 50. |
| `--deny-warnings` | `check`, `run`, `build`, `verify` | Treat source warnings as errors. In `verify`, this makes spec lints errors like `--strict`. For a package, set `deny_warnings = true` under `[build]` in `Aura.toml`. |
| `--format json` | `check`, `run`, `build` | Include all reported diagnostics and suggested edits in a structured report. |
| `--fix` | `check` | Apply [automatic fixes](/manual/diagnostics#automatic-fixes) to the file and checked modules in its package. Choose one target and a file on disk. The exit status reflects the check after editing. |

Use [Diagnostics](/manual/diagnostics) to interpret the report, silence a
warning on one line or apply an edit in your editor.

Use `aura check --all-targets main.au` to check target-dependent declarations across supported hosted and freestanding configurations. This command needs no cross linker. Pass `--cfg name` or `--cfg name=value` to `build`, `run`, `check` and `test`. Each configuration has its own native cache identity. [Compile-Time Evaluation And Conditional Compilation](/manual/compile-time)

## Running

`run` executes a source file through the MIR runtime:

```bash
cargo run -p aura -- run examples/control_flow/while_break_continue.au
```

Runtime diagnostics include source context where possible.

### Task Workers

A native executable with no reachable task start defaults to one worker.
Other programs default to the available parallelism that the host reports.
The provisional `AURA_WORKERS` environment override accepts a
positive integer up to 4096, including a count larger than the host's
available-core count.

- `AURA_WORKERS=4 aura run app.au` selects four task workers.
- `AURA_WORKERS=1` selects one worker. Tasks still take turns at
  [scheduling checks](/manual/concurrency#workers-and-scheduling).

MIR runs, forced-direct runs, and standalone direct binaries use the same
override. Empty, zero, signed, whitespace-padded, nonnumeric, and overflowing
values stop execution with `AU4006` and identify the raw invalid value.
Checking, analysis, completion, and formatting do not start the task runtime.

### Blocking Operations

Blocking host operations use a separate process-wide pool with two settings:

| Variable | Value | When absent |
| --- | --- | --- |
| `AURA_BLOCKING_WORKERS` | A positive integer. The runtime uses exactly that blocking worker count, without clamping. | The runtime uses available host parallelism, falls back to `4`, and clamps that derived default to `2..=8`. |
| `AURA_BLOCKING_QUEUE_CAPACITY` | A positive integer that bounds accepted jobs waiting in the pool's FIFO queue. Running jobs and callers waiting for admission do not use this capacity. | The pending queue is unbounded. |

MIR execution, direct execution, and launched standalone native binaries
validate both settings before any user code runs. Empty, zero, signed,
whitespace-padded, non-decimal, and overflowing values stop execution with
`AU4006`. The diagnostic names the setting and renders the supplied value. A
non-Unicode value is displayed lossily.

The pool follows these rules:

- The first runtime preflight reads both settings once. The configuration is
  then fixed for the life of the process.
- A valid preflight creates no blocking worker threads. The first submission
  creates the complete configured set. Production reuses it until the process
  exits, and Aura has no shutdown or join surface for it.
- A full bounded queue parks a lightweight task through the scheduler.
- For cancellable I/O, a timeout or cancellation before queue insertion
  prevents submission. The pool discards late results from accepted jobs.
- A task waits through a [blocking foreign call](/manual/ffi) so the
  arguments stay valid until the call returns.
- The bound limits the accepted pending backlog, not running work or admission
  waiters. So it cannot guarantee progress for unrelated blocking I/O while
  all workers are stuck.

## Building

```bash
cargo run -p aura -- build -o ./target/app app.au
```

`aura build` verifies the program at its package's level, then compiles it
to native code with the direct backend and links a standalone executable. A
function whose written contract is not proved stops the build with `AU5151`.
See [Verification in Every Build](/manual/verification#verification-in-every-build). `--backend auto` and `--backend direct` are
accepted and select the same backend. A file without a `main` function or
top-level statements fails with `AU2999`, because it has no entry point.

An installed release archive finds its native runtime relative to `bin/aura`,
under `lib/aura`. It needs only a host C compiler for the final link, or on
Windows the Microsoft linker from the Visual Studio C++ build tools. A binary
built from a source checkout falls back to Cargo-built runtime artifacts, for
contributor convenience.

### Freestanding target selection

Use the same target for source checks and object generation, for example
`aura check --freestanding --target x86_64-unknown-none --kernel kernel.au`
and `aura build --freestanding --target x86_64-unknown-none --kernel -o kernel.o kernel.au`.
The optional x86-64 kernel profile uses the kernel code model and passes
floating-point values in integer registers. No freestanding x86-64 build
uses the red zone.
Set `aura.freestandingTarget` in VS Code to check a board for its target.
The formatter preserves the contents of assembly strings. Verification
reports AU4035 when it encounters assembly.
[Freestanding Builds](/manual/freestanding)

### Development Builds

`aura build --dev -o app app.au` is for the time between an edit and the
next run. A rebuild compiles only the parts of the program that the edit
changed:

```console
$ aura build --dev -o app app.au
aura: built `app` with direct backend (dev, compiled 64 of 64 units)
$ aura build --dev -o app app.au
aura: built `app` with direct backend (dev, compiled 3 of 64 units)
```

- The program is proved as in any build, at the same time as it compiles.
  Nothing is linked when verification fails. `--no-verify` skips it.
- The code is unoptimized and keeps every run-time check, so it traps where
  a release build would, with the same message.
- `build.debug` is true, as in a `--debug` build. There is no
  debug information.
- Compiled parts are kept in Aura's cache directory for each source path.
  Those of a program not built for 30 days are removed.
- On Linux and macOS the binary loads the Aura runtime from the cache
  directory. It runs on the machine that built it. Use `aura build` for a
  binary to copy or ship, and build again if the cache was cleared.

`--dev` does not combine with `--debug`, `--lib`, `--target`,
`--freestanding` or `--remove-proved-checks`.

### Debug Builds

`aura build --debug -o app app.au` builds a binary for a debugger:

- The code is unoptimized, and every Aura statement has a line-table
  entry, so a debugger stops on breakpoints and steps one statement at a
  time.
- Each function is named in the call stack. Each local that fits in one
  word is described, with its Aura type: numbers and `bool` show their
  value, `str`, `list[T]`, `dict[K, V]`, and other runtime values show what
  `print` would write, and a plain class shows its fields.
- Nothing is stripped. On macOS, `dsymutil` writes the debug information to
  `app.dSYM` beside the binary.
- The build reports ``aura: built `app` with direct backend (debug)``.

Plain lldb can debug the binary. Load the extension's formatter to see Aura
values as `print` writes them:

```text
lldb ./app
(lldb) command script import /path/to/tools/vscode-aura/debug/aura_lldb.py
(lldb) breakpoint set --file app.au --line 12
(lldb) run
(lldb) frame variable
```

A debug build runs slower than a normal one. A union, a callable, and a
class with a field that is itself more than one word are not shown yet. A
value whose last use has passed has already been released, so it reads
`<unset>` or null.

### Building for WebAssembly

Use `--target` to select the host interface. Both commands produce a
`.wasm` file. See [WebAssembly](/manual/webassembly) for setup and limits.

```sh
aura build --target wasm32-wasip1 -o hello.wasm examples/webassembly/hello.au
aura build --target wasm32-unknown-unknown --lib -o exports.wasm examples/webassembly/exports.au
```

### Building for Another Machine

On a Linux host, `aura build --target <name>` builds a program for a Linux
machine other than the build machine:

| Target | Program |
| --- | --- |
| `x86_64-unknown-linux-gnu` | x86-64, linked against glibc. |
| `aarch64-unknown-linux-gnu` | arm64, linked against glibc. |
| `x86_64-unknown-linux-musl` | x86-64, fully static. |
| `aarch64-unknown-linux-musl` | arm64, fully static. |

```bash
aura build --target x86_64-unknown-linux-musl -o app app.au
aura build --target aarch64-unknown-linux-gnu -o app-arm64 app.au
```

- A musl program holds its C library and names no dynamic linker. It runs
  on any Linux kernel of its architecture: Alpine, a glibc distribution,
  or a container image with nothing else in it.
- A musl program runs about as fast as the glibc build of the same
  source. On x86-64 the cross-language programs measured take 0.94 to
  1.09 times as long. The runtime copies and compares memory with its own
  routines, because musl's are slow.
- A musl program reads its arguments from `/proc/self/cmdline`, and from
  its own first stack page where `/proc` is not mounted.
- A musl program cannot load a shared library when it runs. Native
  libraries that packages name under `[ffi]` must be static.
- The link runs a C compiler driver. A target of the build machine's
  architecture uses `CC` or `cc`. A target of another architecture uses
  `<arch>-linux-gnu-gcc`, which Ubuntu installs with
  `gcc-aarch64-linux-gnu` or `gcc-x86-64-linux-gnu`. `AURA_TARGET_CC`
  names another driver. A musl target needs no musl compiler.
- Each target has its own Aura runtime library, in
  `lib/aura/targets/<target>` of the installation. A target pack holds
  it, and the installer adds the pack of each target it is given:

  ```bash
  curl -fsSL https://johnolafenwa.github.io/Aura/install.sh | sh -s -- --target x86_64-unknown-linux-musl
  ```

  The installer also replaces the packs already installed, so
  `aura upgrade` keeps them in step with the compiler.
- An Aura installed with apt takes a pack from the release page:
  `sudo tar -xzf aura-<tag>-target-<target>.tar.gz -C /usr --strip-components=1`.
  A pack belongs to one build of `aura`. `aura build --target` refuses a
  pack of another build and names both.
- A source checkout builds the target's runtime library with Cargo: add
  the Rust target of the same name with `rustup target add`, and see
  `scripts/cross-target-env.sh` for the C compilers the build needs.
- `--target-cpu` takes the CPU names of the target's architecture.
  `native` names the build machine's CPU and is refused with `--target`.
- The build machine's own target is an ordinary build.
- An unknown name, a freestanding target name, or a host that is not
  Linux ends the command with exit status 2.
- `aura run` and `aura test` always build for the build machine.

### Target CPU

`aura build` and `aura run` compile for a generic CPU of the host
architecture, so a built binary runs on every machine of that architecture.
`--target-cpu <name>` picks another instruction set for the program's
compiled code:

| Name | Instruction set |
| --- | --- |
| `generic` | The baseline of the architecture. This is the default. |
| `native` | Everything the CPU of the build machine has. |
| `x86-64-v2` | x86-64 only: SSE4.2 and POPCNT. |
| `x86-64-v3` | x86-64 only: AVX2, FMA, and BMI2. |
| `x86-64-v4` | x86-64 only: AVX-512. |

```bash
aura build --target-cpu native -o app app.au
```

- `AURA_TARGET_CPU` names the CPU when the option is absent. The option
  wins.
- A name the host does not accept ends the command with exit status 2 and
  lists the accepted names.
- A binary built for a CPU runs only on a CPU with those instructions. On
  an older CPU it stops with an illegal-instruction signal. A `native`
  build is for the machine that builds it.
- The choice does not change a result. Aura never fuses a multiply and an
  add, so a `native` build prints the same floats as a `generic` one.
- The name is part of the native cache key. For `native` the key holds the
  CPU and feature list that LLVM detects.
- The MIR backend ignores the option.

The Array kernels in the runtime do not need the option. They pick the widest
copy the CPU has when the program starts. See
[Kernel Width](/manual/numeric-arrays#kernel-width).

### Keeping Native Symbols For Profiling

Set `AURA_NATIVE_KEEP_SYMBOLS=1` to skip the post-link `strip` step. This works
when you build a user executable or run with the direct backend. For example,
this command keeps the available symbols:

`AURA_NATIVE_KEEP_SYMBOLS=1 aura build --backend direct -o fib fib30.au`

The option follows these rules:

- Only the exact value `1` enables it. An absent or different value keeps the
  normal stripping policy.
- It is part of the native cache key, so profiling executables and normally
  stripped executables use separate cache entries.
- It applies to every built executable.
- It changes symbol retention, not language behavior or source diagnostics.

It does not restore symbols already removed from the runtime archive. To
profile a source build, build the release compiler and runtime with
`CARGO_PROFILE_RELEASE_STRIP=none`, and keep native symbols during the user
build.

## Native Executable Profile

Workspace release builds of Aura 0.19.0 use `opt-level=3`, fat LTO, one codegen
unit, `debug=false`, and `strip="symbols"`. Panic unwinding stays enabled for
the runtime's `extern "C-unwind"` boundaries. This profile reduces shipped
compiler metadata. It does not strip the runtime archive's linkable symbols or
change the default MIR execution mode.

Every build except a [debug build](#debug-builds) requests unused-section
removal: `-Wl,-dead_strip` on macOS, `-Wl,--gc-sections` on Linux, and
`/OPT:REF` with `/OPT:ICF` on Windows. After a successful link on macOS or
Linux, Aura uses `strip -S -x` for programs that use foreign functions or
assembly. This keeps global symbols for the foreign function interface.
A Windows build and a `--target` build have no separate strip step.

On Linux, a program with an empty foreign link plan, no foreign calls
and no inline assembly uses `strip --strip-all`. This drops the static
symbol table and keeps the symbols that the dynamic linker needs.

On macOS, a release build with default symbol retention also discards unused
dynamic library load commands when the program has an empty foreign link
plan and uses neither foreign calls nor inline assembly. These executables
use `strip -u -r` to retain undefined and dynamically referenced symbols.

- On macOS and Linux the host C toolchain must supply `strip`. Missing or
  failing stripping is a build error.
- Aura's embedded source metadata keeps typed call frames, task ancestry, and
  source-located traps. Native debugger symbol information is reduced.
- No separate debug companion artifact is emitted, except the `.dSYM` of a
  macOS debug build.
- The runtime archive stays intact.

[Performance](performance.md#executable-size) records the executable-size
measurements and the current limits of these optimizations.

## Stdin Buffers

Editor-style commands can read source from stdin. The supplied path still sets
the package root and local imports:

```bash
cat examples/modules/simple_import.au | \
  cargo run -p aura -- analyze --stdin "$(pwd)/examples/modules/simple_import.au"
```

Stdin analysis and completion do not change package lockfiles.

## Analyze

`analyze` emits machine-readable data for editor tooling:

- diagnostics
- symbols
- hover information
- definition targets

The output is one JSON object with `diagnostics`, `symbols`, `occurrences`,
and `dependencies` arrays. Lines are zero-based. A `character` field is a
zero-based UTF-8 byte offset within its line.

| Array | Entry fields |
| --- | --- |
| `diagnostics` | `code`, `line`, `start_character`, `end_character`, `message`, numeric `severity`, `secondary_spans`, `notes`, `help`, `edits`, and the always-present `call_frames` and `task_ancestry` arrays. |
| `symbols` | `name`, `kind`, `detail`, a range that selects the declared name, and recursive `children`. |
| `occurrences` | `hover` and an optional `definition` range, whose `file_path` may identify another module. A declaration's range selects its name. |
| `dependencies` | The absolute path of each source file read for the modules the file imports, directly or transitively. When a check fails, the list keeps the files read before the failure. |

Analysis frame spans use zero-based coordinates and an optional `file_path`.
An edit includes its range, replacement text, and applicability.

`analyze` exits successfully even when the JSON contains source diagnostics.
The request itself succeeded, and the diagnostics are data. The language
server prefers this compiler-backed analysis when it succeeds.

## Complete

`complete` emits completion items at a zero-based line and character position:

```bash
cargo run -p aura -- complete --line 12 --character 8 --trigger . app.au
```

The result is a JSON array of `{ "name": str, "kind": str, "detail": str }`
objects. `line` and `character` are zero-based, and `character` counts UTF-8
bytes like the `analyze` ranges. `--trigger` uses its first character. The
output is meant for tools, not people, but it helps when debugging the LSP.

## Signature Help, References, And Rename

The compiler owns these queries. The language server advertises signature
help, references, and rename with prepare support. It forwards the current
source and discards cancelled or stale responses. Rename edits include the
document version.

```sh
aura signature-help --line 5 --character 22 --stdin /project/main.au
aura references --line 4 --character 18 --include-declaration --stdin /project/main.au
aura prepare-rename --line 5 --character 7 --stdin /project/main.au
aura rename --line 5 --character 7 --new-name answer --stdin /project/main.au
```

Each command reads source from stdin and returns JSON. They also accept a
source file in place of `--stdin <virtual-path>`. Their positions and ranges
use the Language Server Protocol unit: `character` counts UTF-16 code units.
They do not change source or package lockfiles.

| Command | Result | When refused or unresolved |
| --- | --- | --- |
| `signature-help` | The complete rendered contract, parameter labels, and active parameter. This includes stored `Callable`/`TaskCallable` values, keyword-only slots, and `= ...` defaults. | `null` |
| `references` | Occurrence ranges. | An empty array. |
| `prepare-rename`, `rename` | The selected range and edits, after the compiler rechecks that binding is preserved. | `null` |

Rename refuses builtins, keywords, imported-package definitions, and changes
that would collide or change binding. No lexical rename fallback is used.

## Machine-Readable And Inspection Formats

`ast-json`, `analyze`, `complete`, and `lsp` emit JSON.

- The `analyze` and `complete` shapes on this page are maintained tooling
  contracts for Aura 0.19.
- `ast`, `ast-json`, and `mir` expose compiler inspection data for people and
  tests. Their exact formatting and internal node and block shape are not a
  stable cross-version serialization API.

`aura lsp` is a persistent JSON-lines compiler service. Every request requires
`semantic_interface_version: 20` and the string fields `method`, `path`, and
`source`. `id` is optional and is echoed in the response. The supported
requests are:

```json
{"id":1,"semantic_interface_version":20,"method":"analyze","path":"/absolute/app.au","source":"print(1)\n"}
{"id":2,"semantic_interface_version":20,"method":"complete","path":"/absolute/app.au","source":"value.\n","line":0,"character":6,"trigger":"."}
```

Each response is one line. It contains the same `id`,
`semantic_interface_version: 20`, and either `result` or an `error` string.

- The path gives the virtual source its package and import context.
- Ranges and completion positions are zero-based and use the units of the
  matching command above.
- An optional `overlays` array of `{"path": str, "source": str}` objects gives
  unsaved text for other files. The compiler reads each overlay in place of
  the file at that absolute path. The request's own `source` still wins for
  its `path`.
- A missing or different semantic interface version is an incompatible
  request and returns a schema-mismatch error.

## Output And Exit Status

| Outcome | Exit status and streams |
| --- | --- |
| help/version | `0`; result on stdout |
| malformed command usage | `2`; usage on stderr |
| successful human `check` | `0` with `ok` and a newline on stdout and any warnings on stderr |
| successful JSON `check` | `0` with one report on stdout, including any warnings |
| compile, build, or runtime failure | `1` with diagnostics on stderr |
| `run` with `main() -> None` | `0` |
| `run` with `main() -> int32` | the returned integer requested as the host process status |
| successful `analyze` containing source diagnostics | `0`; JSON on stdout |
| completed human `test` run | `0` when every selected case passes; `1` otherwise; case output and summary on stdout, failures on stderr |
| completed JSON `test` run | `0` when every selected case passes; `1` otherwise; exactly one schema-version-1 document on stdout and no human progress lines |

A broken stdout pipe is a deliberate clean termination and exits `0`. This
lets commands feed consumers such as `head` without printing a secondary
failure.

## Formatting

`aura fmt` rewrites each `.au` file in the given paths into one canonical
layout. With no path it formats the current directory. `--check` writes
nothing and lists each file that would change. `--stdin` formats standard
input and writes the result to standard output.

```bash
aura fmt src
aura fmt --check .
aura fmt --stdin < src/main.au
```

The formatter works on tokens. It applies these rules by default.

| Rule | Behavior |
| --- | --- |
| Indentation | Four spaces per block level. |
| Spacing | One space around binary operators, after a comma, and after a colon in annotations, dictionary entries, and block headers. No space inside brackets, before a comma, before a call or index bracket, or in a slice. |
| Defaults and keywords | No space around `=` in a keyword argument. A parameter default after a type annotation keeps one space on each side. |
| Blank lines | At most two blank lines at module level and one inside a body. Two blank lines separate top-level declarations. No blank line starts a body or ends the file. |
| Reflow | A statement that fits in 88 columns goes on one line. A longer statement breaks its outermost bracket first and puts each element on its own line, indented one level. A list of two or more elements then ends with a trailing comma. A comprehension stays one element. A lambda keeps its parameters in one element, so `(lambda a, b: a + b)` never becomes a tuple. Breaking repeats inward until each line fits. A signature breaks its parameter list before its result type. |
| Magic trailing comma | A bracketed list written with a trailing comma stays one element per line, even when it would fit. A one-element tuple such as `(x,)` is not affected. |
| Comments | A comment stays on the line it started on. A comment inside a bracketed list keeps that list one element per line. |
| Literals | String, f-string, raw string, triple-quoted, and number literals keep their exact source text, including docstrings. |

This input:

```aura
def scale(value:int32,factor:int32=2)->int32:
  return value*factor
def main()->None:
  print(scale(
      4,
      factor = 3))
```

formats to:

```aura
def scale(value: int32, factor: int32 = 2) -> int32:
    return value * factor


def main() -> None:
    print(scale(4, factor=3))
```

A statement without brackets cannot break, so it stays long. A `match`
expression written in block form inside brackets keeps its original lines,
shifted to the new indentation. Line endings become `\n`, and the file ends
with one newline.

The formatter accepts only source that parses. A syntax error is reported
with its usual diagnostic, and the file is left unchanged. After formatting,
the formatter lexes and parses its own output. It checks that formatting
preserves the input tokens except for optional trailing commas and the import
ordering you select. If the check fails, the command reports an error and
keeps the input.

### Package Settings

Add an optional `[fmt]` table to `Aura.toml` to set the package style.

```toml
[fmt]
line_width = 72
indent_width = 2
quote_style = "single"
trailing_commas = "preserve"
sort_imports = false
```

| Key | Values | Default |
| --- | --- | --- |
| `line_width` | Target column for bracketed reflow, from 20 to 240. | `88` |
| `indent_width` | Spaces per indentation level, from 1 to 16. | `4` |
| `quote_style` | `"preserve"`, `"single"`, or `"double"` for ordinary string literals. | `"preserve"` |
| `trailing_commas` | `"multiline"` adds commas to expanded lists with multiple elements. `"preserve"` retains the source commas. `"never"` removes optional trailing commas. | `"multiline"` |
| `sort_imports` | Sort adjacent single-line top-level imports by module path. Comments and blank lines divide groups. | `false` |

`"never"` keeps a comma in a one-element parenthesized group and commas
that carry comments.
Raw strings, byte strings, f-strings, and triple-quoted strings keep their
spelling. Leave import sorting off when module constants rely on import
order for initialization.

For each file, `aura fmt` and editor formatting use the nearest package
manifest. `aura fmt --stdin` finds the package from the working directory.
Invalid settings produce `AU2116`. Correct the manifest before retrying.

## Linting

`aura lint` reports code that checks but is probably a mistake, dead, or
harder to read than it needs to be. Each finding is a warning with a stable
code and a rule name. A warning never fails the command. A rule set to
`deny` reports an error, and the command exits with status 1.

```bash
aura lint                 # every .au file under the current directory
aura lint src tests       # the given files and directories
aura lint --fix src       # apply the safe edits, then report what is left
aura lint --format json   # one JSON document on standard output
```

Given this file:

```aura
import json

def main():
    flag = true
    if flag == true:
        print(f"yes")
```

`aura lint` reports three warnings: `import json` is never used, comparing
with `true` is redundant, and the f-string has nothing to interpolate.
`aura lint --fix` removes the import, rewrites the test to `if flag:`, and
drops the `f`.

A file that does not check reports its check error instead of lint findings,
and the command exits with status 1. Lint reads ordinary hosted programs. Use
[`aura check --freestanding`](#checking) for freestanding modules.

### Lint Rules

| Code | Rule | Default | Reports |
| --- | --- | --- | --- |
| `AU5001` | `unused-variable` | warn | A local or loop variable that nothing reads. |
| `AU2200` | `unused-import` | warn | An import whose name the module never uses. A from-import reports each unused name. |
| `AU2201` | `unreachable-code` | warn | A statement that control cannot reach: after `return`, `break`, `continue`, or a `todo` stub, or after an `if`, `match`, or `with` whose every branch exits. Only the first such statement in a block is reported. |
| `AU2271` | `unused-private-function` | warn | A module function that is not `public` and that nothing in the file calls. `main`, `test_*`, `bench_*`, `setup`, `teardown`, decorated, lemma, and `export "C"` functions are exempt. |
| `AU2272` | `unused-parameter` | allow | A parameter of a module function or class method that the body never reads. Trait and implementation methods are exempt. |
| `AU2274` | `bool-comparison` | warn | `x == true`, `x != false`, and the like. The fix writes `x` or `not x`. |
| `AU2275` | `constant-condition` | warn | An `if`, `elif`, or `while` whose condition is `true` or `false`. `while true` is not reported. |
| `AU2276` | `self-assignment` | warn | `x = x`. |
| `AU2277` | `plain-fstring` | warn | An f-string with no `{}` placeholder. The fix drops the `f`. |
| `AU2278` | `redundant-pass` | warn | A `pass` in a block that has other statements. |
| `AU2279` | `naming-convention` | warn | A function, parameter, local, or loop variable not in `snake_case`, or a class, enum, variant, trait, or type alias not in `PascalCase`. A local in `UPPER_SNAKE_CASE` is accepted. |
| `AU2280` | `todo-stub` | warn | A `todo` stub. |

`unused-variable`, `unused-import`, and `unreachable-code` are the
[compiler warnings](/manual/diagnostics#warnings) that `aura check`,
`aura run`, `aura build`, and the editor also report. `aura lint` takes these
findings from the compiler, so each one has the same code everywhere and is
never reported twice. A level of `allow` in the `[lint]` table, `@allow`, and
a `# aura: allow(...)` comment silence them in those commands too.

`unused-import` removes an import only when the file still checks without
it, so an import that matters in a way the source does not show is never
reported.

### Choosing Levels

Each rule has a level: `allow` turns it off, `warn` reports a warning, and
`deny` reports an error. A package sets levels in the `[lint]` table of
`Aura.toml`. Each key takes rule names or codes:

```toml
[lint]
allow = ["naming-convention"]
warn = ["unused-parameter"]
deny = ["unused-import", "unreachable-code"]
```

`allow` applies first, then `warn`, then `deny`. Command-line flags apply
after the manifest, in the order written. `--allow`, `--warn`, and `--deny`
take a rule name, a code, or a comma-separated list. Two names select
several rules: `all` selects every rule, and `warnings` selects every rule
that is at `warn` at that point. `aura lint --deny warnings` fails on any
warning, which suits a CI job. An unknown rule name or an invalid `[lint]`
table reports `AU1230`.

### Turning A Rule Off In Code

`@allow("rule")` above a function turns the rule off in that function. It
takes the same names as the [spec lints](/manual/verification#spec-lints):

```aura
@allow("naming-convention")
def toJSON() -> str:
    return "{}"

def main():
    print(toJSON())
```

A `# aura: allow(rule, ...)` comment turns rules off for its own line. On a
line by itself, it covers the next line too. The comment takes rule names or
codes, and `# aura: allow(all)` covers every rule. The compiler's own
`# allow(CODE)` at the end of a line works for lint rules as well.

```aura
def main():
    answerValue = 42  # aura: allow(naming-convention)
    print(answerValue)
```

### Fixes And JSON Output

A finding can carry an edit, as compiler diagnostics do. `--fix` applies the
edits marked `machine-applicable`, writes each changed file, and lints it
again. An edit that would make the file stop checking is not applied. The
rename that `unused-variable` suggests is marked `maybe-incorrect` and is
never applied.

`--format json` prints one document on standard output:

```json
{
  "schema_version": 1,
  "diagnostics": [
    {"code": "AU2200", "rule": "unused-import", "severity": "warning", "message": "`import json` is never used", "...": "..."}
  ],
  "summary": {"files": 1, "warnings": 1, "errors": 0, "fixed": 0}
}
```

Each entry has the fields of a [compiler diagnostic](#diagnostics), plus
`rule`. A check error in the report has no `rule`. The human form prints the
findings on standard output, followed by a count such as
`3 warnings, 0 errors in 1 file`, or `ok` when there is nothing to report.

## REPL

`aura repl` starts an interactive session. Type Aura code at the `>>>`
prompt. Each input is checked against everything typed before it and run
through the MIR runtime. A bare expression prints its value.

```console
$ aura repl
>>> prices = [3, 5, 8]
>>> sum(prices)
16
>>> def with_tax(cents: int64) -> int64:
...     return cents * 6 // 5
...
>>> with_tax(sum(prices))
19
```

A line that ends with `:` opens a block. Finish it with an empty line. An
open bracket or triple-quoted string also continues onto the next line, at
the `...` prompt.

**How the session works.** The session is one program kept in memory: its
imports, then its declarations, then the statements that ran without error,
in the order typed. A new declaration replaces an earlier one with the same
name. Each input runs the whole program again with the earlier output
hidden, so bindings carry over and only the new output shows. Earlier
statements repeat their side effects, such as writing a file, on every input.
Keep slow or external work in a function and call it once.

An input that fails to check or traps leaves the session as it was. The
error names a line of the session program, which `:show` prints. Bindings
follow the ordinary rules: a name bound without `mut` cannot be bound again.

| Command | Effect |
| --- | --- |
| `:help` | List the commands. |
| `:show` | Print the session as one source file. |
| `:type expr` | Print the type of an expression without running it. |
| `:undo` | Drop the last declaration or statement. |
| `:reset` | Start an empty session. |
| `:load file.au` | Add a file's imports, declarations, and statements. |
| `:quit` | Leave. `:q`, `:exit`, and the end of input also leave. |

An unknown command reports `AU1231`. `aura repl --load file.au` starts from a
file. Imports resolve from the working directory, as for a file saved there,
so a package's modules import as usual.

With standard input from a pipe or file, the REPL prints no banner or
prompts, and exits with status 1 if any input failed. This runs a short
script one input at a time:

```bash
printf 'x = 20\nx * 2 + 2\n' | aura repl
```

## HTML API Docs

Run `aura doc --html DIR` at a package root to document the modules under
`src`.

```bash
aura doc --html api
```

Open `api/index.html` in a browser to search modules and public declarations.
Module pages render docstrings and fenced code blocks. Signatures link to
documented types, and source links jump to numbered lines. The output
contains its stylesheet, search script, and source copies, so the site
works offline. The source copies include private declarations.

To document specific files or directories, pass their paths after the
options. Use `--html` on its own as the output mode.

## Testing

`aura test` finds test cases, runs each one, and reports one result per case.

**Inputs.** With no paths, it recursively reads `.au` files under `tests/`.
Given files or directories, it uses those inputs. Files are visited in
normalized path order.

**Discovery.** Within a file, module functions are discovered in declaration
order.

- A parameterless `test_*` function returning `None` is one case. Its
  canonical name is `path::test_name`.
- A module `test_*` function with parameters is an invalid test declaration.
- Class, trait, and implementation methods are not discovered.
- A file that declares no module `test_*` function is one case named `path`.
  It is entered through `main()` or its top-level statements.

**Filtering.** `-k substring` performs a literal, case-sensitive substring
match over the complete canonical case name. Selection happens after parameter
registrations are expanded, so the substring may select a bracketed case
label.

- `-k` may appear once, and its value must be non-empty.
- A valid filter that selects no cases succeeds with `0 passed; 0 failed`.
- A missing, empty, or repeated filter value is a usage error and exits with
  status 2.

### Setup And Teardown

A file may declare ordinary parameterless `setup()` and `teardown()` module
functions returning `None`. For each selected case, the runner calls setup,
then the case if setup succeeded, then teardown.

- Teardown runs after an attempted setup, even when setup traps.
- Teardown runs after a case trap or a non-zero file-level `main()` result.
- Teardown does not run during discovery.
- A hook with parameters, a non-`None` result, or a name that collides with a
  non-function declaration is a check-time test failure.

Setup, case, and teardown are isolated entries into one module that is already
checked and lowered. The runner does not re-read or re-check the source
between them. Aura values and module-runtime state do not pass between phases
or cases. External effects, such as file writes, stay observable.

The first failure is primary:

- When teardown also fails, human output prints `teardown also failed for ...`
  after the primary failure. JSON stores the teardown failure in the case
  record's `secondary` object with `stage: "teardown"`.
- If setup succeeds and only teardown fails, the teardown failure is primary.

The timeout covers the complete lifecycle. A timed-out worker cannot be
forcibly stopped, so teardown is not promised after a timeout.

### Parameterized Registration

A parameterized `test_*` function is parameterless and returns
`list[(str, def() -> None)]`. The runner calls it once during discovery and
expands its list in order. The canonical case name is
`path::test_name[label]`.

Each tuple holds:

- a non-empty label, unique within that registration
- a named, capture-free, repeatable, parameterless function returning `None`

A `def() -> None` value can hold a closure, but the runner calls each case
by name in a fresh run. A case that captures values is a discovery failure,
which keeps every expanded case independently invocable.

Registration finishes before filtering, and it never runs a returned case. It
never calls setup or teardown either. These are each one discovery failure for
the registration, and none of its cases run:

- a registration trap or timeout
- an invalid returned value
- an empty or duplicate label
- an invalid case function

An empty registration contributes no cases.

Registration stdout is captured once. Human mode writes all registration
stdout before the case results. JSON mode records non-empty registration
stdout in the top-level `discovery` array. Its entries contain `name`, `file`,
and `stdout`, in registration order.

### Test Output Contract

**Human mode.** Each case writes its captured stdout. A passing case then
writes `ok <canonical-name>`. A failed case writes `FAILED <canonical-name>`
to stderr, followed by its ordinary source diagnostic or a runner reason such
as a timeout. Standard output ends with `<passed> passed; <failed> failed`. Test
records and the summary keep canonical discovery order.

**JSON mode.** `aura test --format json` writes exactly one JSON document to
stdout and no human progress lines. The top-level object has:

- integer `schema_version: 1`
- a `summary` object with integer `selected`, `passed`, and `failed` counts
- an ordered `tests` array

Every test record contains `name`, `file`, `outcome` (`passed` or `failed`),
and a non-negative integer `duration_ms` that covers its complete lifecycle.
Non-empty captured output appears as `stdout`.

A failed record has exactly one primary failure form:

- A trapped test contains `diagnostic`, which uses the existing structured
  diagnostic schema, including optional assertion operand records.
- A runner failure contains `reason`.

A second teardown failure appears as `secondary`, with `stage` plus either
`diagnostic` or `reason`. Invalid command usage still goes to stderr and exits
2.

Assertions run normally in every mode. `aura test` has no option to strip
assertions.

**Verification.** Before any test runs, `aura test` verifies the package
modules the test files import, at the package's level, and stops with
`AU5151` when a function fails it. A test file's own functions are not
verified, since their `assert`s are what the run checks. `--no-verify`
skips this step. `aura test --verify` instead first verifies the whole
package in the current directory, every check, as `aura verify` with no
path does. It prints the
verification report, then runs the tests. When a check failed, the command
exits with status 1 and runs no test. In JSON mode a passing verification
adds a `verification` object with the totals to the test document. A
failing one prints the verification document in its place. See
[Verifying a Package](/manual/verification#verifying-a-package).

### Test Coverage

Use coverage to see which lines and branch outcomes your tests execute.
Run this command from the `examples/packages/test_coverage` package.

```sh
aura test --coverage --coverage-lcov coverage.info -k test_positive
```

Open `target/aura-coverage/index.html` to find the untested return in
`src/subject.au`. Run the tests again without `-k` to execute both outcomes.

| Option | Result |
| --- | --- |
| `--coverage` | Prints the number of covered and total lines and branches for each file. Writes a standalone HTML report. |
| `--coverage-html dir` | Writes `index.html` in `dir`. Requires `--coverage`. |
| `--coverage-lcov path` | Writes an LCOV tracefile with line and branch hit counts. Requires `--coverage`. |
| `--format json` with `--coverage` | Adds `coverage.files` to the existing JSON document. Each file has `file`, `lines`, and `branches` fields. The last two fields contain `hit` and `total` counts. |

Coverage includes the package's loaded source and test modules. A standalone
file includes its loaded local modules. External packages and the standard
library are excluded. A compound condition can have several outcomes on one
line. The runner measures interpreted code. Native executables and
compile-time evaluation are outside the report.

Failed tests still produce a report. A timed-out test can contribute partial
hits. Invalid coverage options raise `AU2112`. Check the option table and
provide each path once. An unwritable report path raises `AU4041`. Choose a
writable, distinct location for each report. If a source file becomes
unreadable during coverage setup, `AU4042` names the file. Restore its read
access and run the tests again.

[Design record](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0181-test-coverage.md)

## Benchmarking

To compare [CSV round trips](csv.md#measuring-throughput), run
`python3 benchmarks/csv/compare.py` with `aura` on your path.

Run `aura bench` to measure functions in a native release build. Declare a
module-level `bench_*` function in a file dedicated to benchmarks.

<<< ../../examples/tooling/benchmarks.au{aura}

```bash
aura bench examples/tooling/benchmarks.au --save reference
aura bench examples/tooling/benchmarks.au --compare reference --fail-threshold 10
```

With no paths, the runner walks `tests/`. In a package, put benchmark files
under `src/` or `tests/`. Use `bench_*(seed: int64) -> int64` for a
computation. The runner starts the seed at 1, passes each result into the
next invocation, and consumes the final result. Use `bench_*() -> None` for
work with observable effects. Class methods, traits, and imported functions
are outside discovery.

| Option | Behavior |
| --- | --- |
| `--cfg name[=value]` | Select conditional code with a package feature. |
| `-k substring` | Select canonical `path::bench_name` names containing the case-sensitive substring. |
| `--json` | Write a single versioned JSON report. |
| `--save name` | Save the measurements in `.aura/bench/name.json` under the current directory. |
| `--compare name` | Show the percentage change from each matching saved median. Positive values indicate slower code. |
| `--fail-threshold percent` | Exit 1 if any comparable median increases by more than the given nonnegative percentage. Requires `--compare`. |

A baseline name starts with a lowercase ASCII letter or digit. The remaining
characters may also include underscores and hyphens, up to 64 characters in
total. Windows device names are reserved on all platforms. Run comparisons
from the same directory and use a comparable
machine and configuration.

Each benchmark runs in a separate process. The runner calibrates the number
of iterations per batch, runs three warm-up batches, and times 15 batches.
Timing uses the monotonic clock inside the native executable and covers the
loop and benchmark calls. The report shows the median time per iteration,
the difference between the upper and lower quartiles, and the total timed
iterations. Benchmark standard output is discarded.

JSON has `schema_version: 1` and a `benchmarks` array ordered by name.
Each entry has `name`, `median_ns`, `spread_ns`, and `iterations`. A
comparison also adds `change_percent`, which is `null` when the benchmark
has no positive matching baseline, and `regressed`, which indicates a
threshold violation. The command writes its report before exiting for a
regression.

A missing selection, a build error, a failing benchmark, or an unreadable
baseline exits with 1. An invalid command option exits with 2. `AU2110`
marks an incompatible benchmark signature. `AU2111` marks a benchmark
file with an application entry point or executable top-level statements.
Move benchmarks into their own file and import the code they measure.

## VS Code And LSP

The VS Code extension keeps one persistent `aura lsp` process. It provides
diagnostics, symbols, hover, go-to-definition, completions, and whole-document
formatting through the Language Server Protocol (LSP). Hover, completion, and
signature help show declaration docstrings, as
[Docstrings And API Docs](/manual/docstrings) describes. Requests are debounced, cancellable,
version-guarded, and invalidated by dependency. The server converts compiler
byte offsets to the editor's UTF-16 positions.

The compiler checks each open document against the unsaved text of the other
open Aura documents. A change to an open document refreshes the documents that
import it. When an `.au` file is saved, created, or deleted, the client's
watched-file event refreshes those importers and any document whose last
check failed.

If the compiler process cannot start, a small lexical recovery layer provides
declarations and top-level completion. It does not duplicate compiler
semantics.

Compiler-backed method hover and completion details include the receiver
contract:

- a shared receiver renders as `self`
- a consuming receiver renders as `own self`
- a mutable receiver renders as `mut self`

Ordinary parameter signatures keep their bare, `own`, and `mut` spelling.
Built-in hover and completion detail shows retained-value contracts such as
`list.append(value: own T)`. Class field and enum payload completion detail
renders their implicit constructor ownership as `own`.

The extension also debugs Aura programs. **Aura: Debug File**, the Debug
lens above `def main`, or F5 builds the file with
[`aura build --debug --no-verify`](#debug-builds) and starts LLVM's `lldb-dap`
on it. The build skips verification, because a program worth debugging often
has a check that is not proved yet.
Breakpoints, stepping, the call stack, and local variables then work as in
any VS Code debugger. A `launch.json` entry of type `aura` takes `program`,
`args`, `cwd`, `env`, and `stopOnEntry`. The extension looks for `lldb-dap`
in `aura.lldbDapPath`, then through `xcrun` on macOS, then on `PATH`, as
`lldb-dap`, `lldb-dap-<version>`, or `lldb-vscode`.

Formatting uses the same rules as [`aura fmt`](#formatting). Run the editor's
Format Document command, or set `"editor.formatOnSave": true` for Aura files
to format on save. A buffer with a syntax error is left unchanged.

Useful repository commands:

```bash
npm run check:lsp
npm run test:lsp
npm run check:extension
npm run test:extension
```

### Proof Status In VS Code

Open or save a file to see each function's status above its declaration.
The status bar shows the share of functions proved in the active file.
For example, `1/4 proved (25%)` means one of four functions is proved.
Edit the file to clear the results. Save it to check the new text.

Use **Quick Fix** on a check to open its `aura verify --explain` details
from the saved report. This includes the path through the function when
the solver found one. For a failed check you can also:

- Choose **Add requires** to exclude the reported combination of parameter
  values. For example, `x = -1` suggests `requires x != -1`. Replace
  `condition` when the inputs do not identify literal parameter values.
  Keep the input valid and fix the body if callers should be able to pass it.
- Choose **Mark as trusted** on an unmarked function and replace the
  selected reason. The verifier then relies on the contract at calls and
  skips the body. The runtime still checks the contract.

Turn off `aura.verifyOnSave` to disable these results.
See [Function Statuses](/manual/verification#function-statuses).

## Documentation Site

Serve the VitePress book with:

```bash
npm run docs:dev
```

Build it with:

```bash
npm run docs:build
```

GitHub Pages builds use the same command with `VITEPRESS_BASE=/Aura/`, so
project-page asset URLs are rooted correctly.

## Repository Gates

The local repository gate is:

```bash
npm run ci
```

The gate checks:

- Rust formatting and Rust tests
- native/MIR parity
- LSP tests and coverage
- VS Code extension tests
- compiler coverage
- the docs build
- npm and RustSec audits
- Clippy, with warnings treated as errors
- repository hygiene

GitHub Actions runs the repository gate on Linux, macOS, and Windows. The release
workflow publishes `v*` tag builds as GitHub Release assets. These include the
platform CLI archives, the packaged VS Code extension, and a static docs
archive.

## Grammar

The command line is a tooling protocol, not part of Aura source grammar. Its
maintained invocation forms are the command forms in the table above and the
usage text that `aura help` prints.

- The single-source compiler commands take either one `.au` path or their
  documented `--stdin <virtual-path>` form. The virtual path supplies module
  and package context, and standard input supplies the source text.
- `fmt` and `test` take their documented path lists instead.
- Only `aura run` accepts program arguments, after `--`.
- `check`, `run`, and `build` accept `--format human|json`. It does not change
  how source is parsed.

The [Grammar](/manual/grammar) governs the Aura source these commands accept,
not this page. Command names, options, output formats, and exit statuses are
case-sensitive.

## Typing Rules

`check`, `run`, and `build` use the same package resolver, parser, static
checker, and ownership checker. A program that fails those stages is not
executed or emitted. `analyze` exposes the same semantic model in a
recoverable, editor-oriented report. `complete` queries completion at a
zero-based source position. Inspection commands expose intermediate compiler
data but do not define additional source types.

For `check`, `run`, and `build`, JSON diagnostic mode has schema version `1`
and contains a `diagnostics` array. Inspect the `severity` of each entry.
A warning has severity `warning` unless denied, when it has severity `error`
and the same code.

Each diagnostic carries its stable code, severity, message, optional primary
span, secondary spans, notes, help, machine-applicable edits, `call_frames`,
and `task_ancestry`.

- The frame arrays are always present.
- Call frames are ordered innermost first. Task ancestry is ordered youngest
  first.
- Every public schema-version-1 frame span has a required `path` and its own
  coordinates. Multi-file failures do not rely on the primary span's path.

The `analyze` and persistent-service representations carry the same semantic
diagnostic information in their zero-based editor-coordinate shapes. There,
`file_path` is optional only for source-only analysis.

## Runtime Semantics

`check` runs no program code. `run` executes checked MIR and forwards the
arguments after `--` to `sys.args()`. `build` emits a standalone host
executable with the direct backend. A failure to emit directly is an error.
The built program keeps the checked language semantics.

See [Output And Exit Status](#output-and-exit-status) for the stream and
status rules.

## Ownership And Evaluation Order

The choice of CLI command or output format does not change Aura ownership,
borrowing, cleanup, or evaluation order. `run` and a built program must observe the same left-to-right source evaluation and
the same resource cleanup rules.

Tool-side writes are explicit:

- `check --fix`, `fmt` without `--check`, `deps update`, and successful lockfile-producing
  package commands may write files.
- `analyze --stdin` and `complete --stdin` do not write a lockfile.

Source received through `--stdin` is not kept after the command or service
request. Its virtual path still matters for imports, module identity, and
diagnostic locations.

## Diagnostics

Compiler-backed commands can report any code in the append-only registry.
[Diagnostics](/manual/diagnostics) defines the structured schema and each
code's precise rules.

| Code | Meaning |
| --- | --- |
| `AU1001` | invalid lexical input |
| `AU1002` | invalid f-string delimiter |
| `AU1101` | invalid syntax |
| `AU2001` | name-resolution failure |
| `AU2002` | type mismatch |
| `AU2003` | unsupported operator |
| `AU2004` | argument-binding failure |
| `AU2005` | unsupported syntax or feature |
| `AU2006` | builtin method collision |
| `AU2007` | builtin function redefinition |
| `AU2008` | equality unavailable |
| `AU2010` | union member or context failure, including an extern union other than the `Handle \| None` result |
| `AU2011` | ambiguous union injection |
| `AU2012` | cyclic type alias |
| `AU2013` | union pattern coverage failure |
| `AU2014` | invalidated narrowing |
| `AU2015` | callable contract mismatch |
| `AU2017` | context manager protocol |
| `AU2200` | unused import |
| `AU2201` | unreachable statement |
| `AU2999` | general compile-time rejection without a narrower code |
| `AU3001` | use of a moved value |
| `AU3002` | borrow violation |
| `AU3003` | mutability violation |
| `AU3004` | invalid ownership mode |
| `AU3005` | non-copy indexed read |
| `AU3006` | non-copy indexed compound assignment |
| `AU3007` | non-cloneable state duplication |
| `AU3008` | non-transferable task or Queue boundary |
| `AU3009` | single-consumer task-result duplication |
| `AU3010` | view escape or returned-view provenance failure |
| `AU3011` | collection mutation under a live element view |
| `AU4001` | general runtime trap |
| `AU4002` | arithmetic overflow or underflow |
| `AU4003` | bounds or lookup violation |
| `AU4004` | zero divisor |
| `AU4005` | resource, allocation, or I/O failure |
| `AU4006` | invalid runtime configuration |
| `AU4007` | numeric Array shape or reduction violation |
| `AU5001` | unused local binding |

Human diagnostics start with `error[AU####]` or `warning[AU####]`.
The compiler shows source context when a span is available. After the ordinary notes come readable call-chain and task-entry
notes, built from the typed frame arrays. These generated lines are not
repeated in the structured `notes` field.

`--format json` emits the schema-version-1 report on standard error for a
failing `check`, `run`, or `build`.

Some failures are CLI errors, not Aura-language diagnostics: usage errors,
missing command-line operands, and host failures that stop the tool itself
from starting. They print usage or a tool error and have no `AU####` code.

## Backend Support

All maintained execution routes share the parser, checker, package resolver,
diagnostic model, analysis engine, and MIR lowering.

| Backend | Behavior |
| --- | --- |
| `aura run --backend mir` | The default. Executes the lowered MIR. |
| `aura run --backend direct` | Builds a native binary with the direct backend and executes it. A build or launch failure is an error. A forced `direct` run never degrades, so a parity or benchmark caller cannot silently measure the other backend. |
| `aura run --backend auto` | Prefers the direct backend. Falls back to the MIR runtime only when direct building or launching is unavailable. |

Once a direct child runs under `auto`, its outcome is final and never triggers
MIR fallback. This covers an Aura trap, signal termination, a wait failure, and
a diagnostic-protocol failure. When a fallback happens, human mode prints the
reason on standard error before the MIR program runs. JSON mode includes it in
the final structured report after execution.

Every backend observes the same program arguments, standard output, exit code,
and complete runtime diagnostic, including typed call frames and task
ancestry.

`aura run` defaults to `mir` for the interactive edit-run path. `aura build`
always uses native direct emission. Maintained measurements put a cold miss at about 1.3
seconds. A native hello-world executable is 973,016 bytes on Linux x86-64; the
[Performance](/manual/performance#executable-size) chapter has the size table. Each cache hit reads, hashes, and privately materializes the
artifact. Workloads dominated by programs seen once, including CI, still pay
the cold path on every program.

### Direct Runs In JSON Mode

For `--format json` on maintained Unix hosts, the CLI supplies a private
trap-signal pipe and a separate diagnostic-data pipe bounded to 1,048,576
bytes.

- A native child that traps signals the trap and writes exactly one
  EOF-delimited, compiler-owned diagnostic JSON record. It suppresses human
  stderr only after that write succeeds.
- Native initialization owns both descriptors, marks them close-on-exec, and
  removes their internal environment entries before user code runs. An
  Aura-started subprocess cannot observe them or delay EOF.
- No signal or record is written for a normal `main` result, including status
  `1`. The CLI does not infer a trap from a process status or parse human text.
- A trap signal without one valid record is a hard host execution failure.

Human direct runs create no private protocol. The child renders its complete
human diagnostic.

### Native Cache

The native path is content-addressed. A successful direct build atomically
publishes three things into the cache: its binary, that artifact's SHA-256,
and a key-bound unique entry identity. The cache key covers:

- native cache format `v10`
- compiler-owned semantic-interface schema version `20`
- this compiler's version
- the host target
- the backend
- the exact linked runtime archive content
- its ordered native link arguments
- the complete lowered program, which already includes the entry source and
  every resolved dependency source

The format and semantic identities are independent key fields. Changing
compiler-owned type or ownership metadata invalidates artifacts even if the
native container format is still readable. Cache artifacts above 512 MiB are
not kept, and the just-built program still runs.

A later run with the same inputs requires a regular directory and bounded
regular sidecars. It verifies the entry identity, digest, artifact size,
execute permission, and platform-native executable shape before it uses the
entry. It then launches a private copy of exactly those verified bytes through
a native execution path with no shell fallback. Replacing the shared cache
pathname after verification cannot substitute different bytes.

These make the entry a cache miss: missing or mismatched metadata, truncation,
a non-regular member, a lost execute permission, or an executable-format or
architecture rejection. Aura then quarantines and removes that exact entry and
rebuilds before running.

Environmental launch failures are not evidence that verified cache bytes are
corrupt. These include a temporary-directory failure, a process-resource
failure, and a `noexec` mount. Aura keeps the entry, and reports the failure or
falls back according to the selected backend.

### Concurrent Builds

On maintained Unix hosts, processes coordinate cache setup with two kinds of
lock:

- A short runtime-identity lock protects source-checkout runtime discovery.
- A separate writer lock for each content key protects the
  miss/recheck/build/publish sequence.

So N concurrent cold runs of the same program perform one build. After it is
published, the other N-1 processes recheck and use the verified entry.
Existing verified hits take the optimistic read path and do not wait for a
writer that holds that key. Locks are released before the linked output runs.
Atomic publication and invalidation still ensure that readers never observe a
partial entry, and that a stale invalidator cannot delete a replacement
published for the same key.

### Progress Notices

In human mode, a native `run` flushes these exact lines:

- `aura: waiting for a concurrent build...` before it blocks on another
  builder
- `aura: building native program...` before it starts building a native
  program artifact

A source-checkout `aura build` flushes the same exact wait line before it
blocks on another process that is refreshing the shared runtime. The reporter
prints each notice at most once per invocation.

JSON `run` mode provisionally puts the one-document stderr contract ahead of
immediate progress. It buffers the same exact strings. It emits them in a
successful report's `progress` array or in a failed diagnostic's `notes`. A
JSON build failure also keeps a buffered wait notice in the diagnostic's
`notes`.

A successful `auto` run fallback also carries
`fallback: {"from":"direct","to":"mir","reason":"..."}`. A failed MIR fallback
keeps the direct failure and progress as diagnostic notes. Tools should not
expect real-time progress in JSON mode until a structured streaming contract
is ratified.

### Cache Directory

`AURA_CACHE_DIR` selects the cache directory. The default is
`~/.cache/aura/native`.

The directory is a trust boundary. Its colocated SHA-256 detects corruption,
but it does not authenticate bytes written by a hostile account. The root must
be private to the current OS user, and every writer with access to it must be
trusted. On the maintained Unix hosts, Aura rejects a root that another user
owns or that group or other can write. It creates or tightens accepted cache
directories to mode `0700`.

- Private launch copies are removed after the child exits.
- Each launch carries an inherited exclusive lease. Later cleanup keeps the
  directory while either the `aura` parent or the native child still uses it.
- Interrupted cache-publication, memo, and quarantine stages are collected
  only after their encoded 24-hour grace period, and only once their owner
  process is gone.
- An installed immutable runtime can still perform a direct build when
  caching is disabled or unavailable. No cache lock is needed merely to build,
  and the uncached artifact is not kept.

### Language Server Compatibility

The language server delegates semantic analysis and completion to the
persistent compiler service. Every JSON-lines request and response identifies
semantic-interface schema version `20`. A missing or different identity closes
the incompatible service. It also invalidates all document analysis before the
lexical recovery path is used, so cached function-type or ownership metadata
cannot cross compiler versions. The lexical fallback is recovery-only. It is
not a second language implementation.

### Backend Parity

Backend parity is a release gate. A construct accepted by one maintained
execution backend must have the same observable result or complete diagnostic
in the other. This includes frame records and their source paths, subject only
to the platform limits documented below. The parity harness performs no
MIR-specific frame-note masking.

## Agent Evaluation

The repository's agent evaluation suite compares contract-first Aura, plain
Aura and Python on shared tasks with hidden tests. Run
`python3 scripts/agent-eval.py --help` from the repository root. The
[suite README](https://github.com/johnolafenwa/Aura/tree/main/benchmarks/agent_eval)
describes adapters, task selection and the report.

## Limits And Implementation-Defined Behavior

- Native linking requires a supported host C compiler, or the Microsoft linker
  on Windows, and the installed Aura runtime layout described above.
- `ast`, `ast-json`, and `mir` are inspection formats, not stable
  serialization APIs.
- The formatter has one canonical layout. An optional `[fmt]` table in
  `Aura.toml` sets the line width, indent, quotes, trailing commas, and import
  sorting (see [Package Settings](#package-settings)). A statement without
  brackets cannot break, so it can exceed the line width.
- `aura test` discovers tests by the `test_` name prefix, not by annotation.
- A timed-out test worker cannot be forcibly stopped inside the CLI process.

Filesystem path interpretation, process exit-code width, executable format,
linker selection, and the availability of Unix-only APIs follow the maintained
host platform. [Current Limits](/manual/current-limits) collects the package
graph, source-size, recursion, runtime, and backend limits.

## Status

The commands and contracts this page documents as maintained are implemented
in Aura 0.19. CLI, compiler, LSP, extension, backend-parity, and
repository-gate tests cover them. `analyze`, `complete`, and diagnostic schema
version `1` are maintained tooling contracts. Internal AST and MIR layouts are
deliberately unstable.

Aura 0.19 has no package registry, no publishing and installation workflow, and no annotation-based test discovery. Its maintained execution engines are the MIR runtime and the direct
native backend.

Design record:
[ADR-0031: CLI backend defaults](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0031-cli-backend-defaults.md).
