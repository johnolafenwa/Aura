# Sandbox Module

A sandbox runs Aura code in a process of its own, with a limit on what it can
use. The code gets the memory, the time, the files and the network that you
name, and nothing else. When it breaks a limit, the system stops that process.
The caller gets an error value and keeps running.

```aura
import sandbox
```

There are three ways to limit work:

| Use | What it limits | Runs in |
| --- | --- | --- |
| [`sandbox.run`](#sandbox-run) | One call of a function | A process of its own |
| [`aura run --sandbox`](#a-whole-program) | A whole program | A process of its own |
| [`control.budget`](/manual/failure-recovery#control-budget) | The time of one call | The calling task |

Sandboxes work on Linux and macOS. See [What Each System Enforces](#what-each-system-enforces).

::: warning
A sandbox contains mistakes: a runaway loop, a memory leak, a wrong path. It
is built to hold hostile code too. A first security review found problems,
which are fixed, apart from the limits listed in
[Limits Of A Sandbox](#limits-of-a-sandbox). Read them first. The sandbox is
still new, so do not make it the only thing between hostile code and your
machine.
:::

## sandbox.run

Signature: `sandbox.run(limits: sandbox.Limits, function, arguments...) -> Result[T, sandbox.Error]`

The call starts a process, runs `function(arguments...)` in it, and waits for
the end. `T` is the function's return type.

This program runs three functions. The first returns a value. The second tries
to read a file that it was not given. The third never ends.

<<< ../../examples/sandbox/run_function.au{aura}

```text
3 words
true
the search used all its CPU time
still running
```

### Limits

`sandbox.Limits` names what the function may use. Every field has a default,
so `sandbox.Limits()` lets a function compute and print. It can use any amount
of memory and time, and no files, network or environment variables.

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `memory` | `str \| None` | `None` | The most memory, such as `"256MB"`. |
| `cpu` | `Duration \| None` | `None` | The most CPU time, added over all threads. |
| `wall` | `Duration \| None` | `None` | The most time from start to end. |
| `read` | `list[str]` | `[]` | Files and directories the function can read. |
| `write` | `list[str]` | `[]` | Files it can read and change, and directories in which it can also create and remove files. |
| `net` | `list[str]` | `[]` | Addresses it can connect to, as `"host:port"`. |
| `env` | `list[str]` | `[]` | Environment variables it can see. |
| `allow_partial` | `bool` | `false` | Accepts a limit that this system holds only in part. |

- **Memory.** Write a whole number and a unit. `KB`, `MB` and `GB` are powers
  of 1000. `KiB`, `MiB` and `GiB` are powers of 1024. The least is `1MiB`.
- **Files.** A directory covers everything inside it. A single file in `write`
  can be read and changed, but not removed or replaced. Each path must exist
  when the call starts. A relative path starts from the current directory.
  Links are followed first, so the limit applies to the real file. The function
  can create files and directories. It cannot create links or change who may
  use a file.
- **Network.** `*` stands for any host or any port, as in
  `"api.example.com:443"`, `"*:443"` or `"localhost:*"`. The name must match
  what the function writes, apart from upper and lower case. A rule for
  `localhost` does not cover `127.0.0.1`. An entry that is not a host and a
  port, such as `*.example.com:443`, gives `Invalid`.
  The function can open TCP connections, also through `http`. It cannot listen
  or send UDP packets.
- **Environment.** A name that is not set in the caller stays unset. The
  variables that change how the system loads libraries, such as `LD_PRELOAD`,
  give `Invalid`.

The function can always read the system's time zone files. It can never start
another program or another sandbox.

### Errors

| `sandbox.Error` variant | What happened |
| --- | --- |
| `Trapped(trap: control.Trap)` | The function trapped. The trap has the code, message and call chain, as in [`control.recover`](/manual/failure-recovery#the-trap-value). |
| `OutOfMemory(limit: str)` | It needed more memory than `memory`. |
| `OutOfCpu(limit: Duration)` | It used more CPU time than `cpu`. |
| `TimedOut(limit: Duration)` | It ran longer than `wall`. |
| `Exited(status: int64)` | C code ended the process before the function returned. |
| `Crashed(signal: int64)` | A signal ended the process, as when C code reads memory that is not there. |
| `Unsupported(limit: str, reason: str)` | This system cannot hold the limit. Nothing ran. |
| `Invalid(message: str)` | A limit is not written correctly, or names a path that does not exist. Nothing ran. |
| `Failed(message: str)` | The process could not start, or its result was not usable. |

`print(error)` and `str(error)` give one line that names the limit.

### Functions And Values

Arguments are copied into the new process and the result is copied back, so
both must be plain data:

- numbers, `bool`, `str`, `None` and `Duration`
- tuples, unions, `list`, `dict`, `set` and `Result` of plain data
- classes and enums whose fields are plain data

The compiler refuses everything else with `AU3008`: open files, sockets,
queues, tasks, closures, trait objects, and classes with a `__drop__`. A
result also cannot hold a class with an `invariant`, because the value comes
from code that the sandbox does not trust.

- The function is named: a `def` at the top level of a module. A lambda or a
  stored function is refused, because the new process has none of the
  caller's variables.
- Every argument is given, including those with a default.
- A parameter cannot be `mut`.
- An argument that is not Copy moves into the call, as it does with
  `TaskGroup.start`. Pass `value.clone()` to keep it.

What the function prints goes to the caller's output through a pipe, so the
function has no terminal. Files that it changed before a limit stopped it stay
changed.

A result can take up to 64 MiB on its way back and 1 GiB in the caller's
memory, and nest up to 200 levels deep. A larger or deeper one gives `Failed`.

### Tasks

A call blocks its task, not the thread, so other tasks keep running and
several sandboxes can run at once. Cancelling the task ends the process, and so
does the end of the program that made the call. The function can start tasks of
its own, which share its limits.

## A Whole Program

`aura run --sandbox` runs the program itself in a sandbox:

```bash
aura run --sandbox --memory 512MB --wall 30s --read data report.au
```

| Flag | Meaning |
| --- | --- |
| `--memory SIZE` | The most memory, such as `512MB`. |
| `--cpu TIME`, `--wall TIME` | The most CPU time and the most time. Write a whole number and `ms`, `s`, `m` or `h`. |
| `--read PATH`, `--write PATH` | A file or directory. Repeat the flag for more. |
| `--net HOST:PORT` | An address to connect to. Repeat the flag for more. |
| `--env NAME` | An environment variable. Repeat the flag for more. |
| `--allow-partial` | Accepts limits that this system holds only in part. |
| `--package-grants` | Also allows what the package's own `[sandbox]` section asks for. |
| `--allow-ffi` | Lets a package with C libraries or assembly run. |

Without other flags the program can compute, read its input and print. The
source files are read before the limits begin, so they need no `--read`.

Nothing of the program runs before the limits hold, with these consequences:

- The build uses no network. Git dependencies must be downloaded already, which
  `aura deps update` does.
- A package with C libraries or assembly is refused with `AU2152`. The system
  runs the startup code of a C library before the limits begin, so pass
  `--allow-ffi` only for libraries you trust.

The compiler and Z3, the solver that checks proofs, run outside the sandbox
and without its limits. They read the program's source files before it starts.

The limits can also stand in the package's `Aura.toml`:

<<< ../../examples/sandbox/plugin/Aura.toml{toml}

The keys are the names of the limits, with `allow_partial = true` for
`--allow-partial`. Paths start at the directory of `Aura.toml`. The section
applies only with `--sandbox`, and a flag on the command line replaces the key
of the same name.

A package can always limit itself further, so its `memory`, `cpu` and `wall`
apply. It cannot give itself access. Its `read`, `write`, `net`, `env` and
`allow_partial` apply only with `--package-grants`, and without that flag a
note says that they were left out. Read the section before you pass the flag to
a package that someone else wrote:

```bash
aura run --sandbox --package-grants examples/sandbox/plugin/src/main.au
```

The program's exit status is passed on. A program that a limit stopped ends
with status 1 and the error `AU4011`. A limit that is not written correctly is
`AU2152`.

A program under `aura run --sandbox` cannot call `sandbox.run`, because no
sandbox can start another process.

## What Each System Enforces

| Limit | Linux | macOS | Windows |
| --- | --- | --- | --- |
| `memory` | yes | in part, with `allow_partial` | no |
| `cpu` | yes | yes | no |
| `wall` | yes | yes | no |
| `read`, `write` | yes | yes | no |
| `net` | yes | yes | no |
| `env` | yes | yes | no |
| No other programs | yes | yes | no |

A limit that the system cannot hold is never skipped in silence. The call
returns `Error.Unsupported`, which names it, and the function does not run.

**Linux** needs Landlock, which came with Linux 5.13 and must be turned on.
Most distributions turn it on. The system refuses memory above the limit
before the program can use it. A C library that starts a thread while it loads
makes the call `Failed`, because the limits could not hold that thread.

**macOS** has no dependable memory limit for one process. Aura watches the
process and stops it after it goes over, so a program that allocates quickly
can go past the limit first. In our tests an Aura program that filled lists
stopped within 11 MB of its 256 MB limit. Four threads that wrote memory as
fast as they could got up to 137 MB past it. Files that C code maps into memory
and memory that it offers back to the system do not count. Pass
`allow_partial=true` to accept that.

The first call of a program on macOS also starts a small process named
`aura-sandbox-guard`. It ends the sandboxes if the program is killed, and ends
with the program.

**Windows** returns `Unsupported` for every sandbox. `control.budget` works
there.

`sandbox.run` starts the running program again, so it needs a program made by
`aura build` or run by `aura run`. A C library made by `aura build --lib`
returns `Unsupported`. [Freestanding](/manual/freestanding) and
[WebAssembly](/manual/webassembly) builds refuse the call when they compile.

## Cost Of A Call

Each call starts a process, which takes about 3 ms on Linux and 20 ms on
macOS. We measured 200 calls of an empty function: on Linux 6.18 with a
2.1 GHz Xeon, and on GitHub's virtual machines with macOS 15 and macOS 26. On a
Mac with an M2 Pro a call in our tests took about 10 ms, and the first call of
a program about 80 ms. Copying large arguments and results adds to that.

Use a sandbox for work that is worth a process: a plugin, one request, one
file from a stranger. For small steps, call the function directly or use
`control.budget`.

## Limits Of A Sandbox

- On both systems, code in a sandbox can still ask whether a file exists, how
  large it is, who owns it and where a link leads. It cannot read the names in
  a directory or the contents of a file.
- Text from the sandbox can hold control sequences, as any program's can. A
  terminal that shows it may change its colors, its title or what it displays.
- A program under `aura run --sandbox` shares the caller's standard input, so
  it can read what you type while it runs.
- `aura run --sandbox` compiles and proves the program outside the sandbox.
  Only the running program is limited.
- A limit on `write` does not limit how much is written.
- `net` allows a name, and the caller looks the name up when the function
  connects. If the name leads to a machine on your own network, the function
  reaches that machine. Allow a number such as `"203.0.113.7:443"` to fix the
  target. The system does not let Aura stop a search for a name, so one can go
  on in the caller for a while after the function ends.
- `read=["/"]` allows every file you can read, including keys and passwords.
  On Linux it also shows the command lines of other programs, through `/proc`.
  Allow only the directories the function needs.
- Give `write` a directory of its own, not the shared temporary directory or
  one that holds programs. Whatever runs or opens those files next trusts what
  the sandbox wrote. macOS goes by the name of a path, so a directory that
  another program moves to that name while the function runs is open to it.
- With `sandbox.run`, a C library that the program links is loaded before the
  limits start, so its startup code runs without them. The sandbox holds the
  function, not the program that calls it.
- `memory` counts what the process has to itself. The system also keeps a
  little memory for its open files and pipes, which does not count. On macOS
  mapped files and memory offered back to the system do not count either, and a
  program can go past the limit before Aura stops it.
- Check a result before you act on it. Its type is right, but its values are
  whatever the code in the sandbox chose, also in private fields.
- `cpu` and `wall` are checked every few milliseconds, so a function can run
  slightly longer than the limit.
- The function starts with fresh module state.
- [`aura verify`](/manual/verification) proves the function's `requires` at
  the call and checks its body as usual. It assumes nothing about the result.
