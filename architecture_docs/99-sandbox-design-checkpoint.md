# Sandboxed Calls and Time Budgets

Two ways to bound work: a process that holds everything
([ADR-0315](decisions/0315-sandboxed-calls-run-in-a-process.md)) and a deadline
inside a task ([ADR-0316](decisions/0316-time-budgets.md)).

## The Path of a Call

1. The checker types `sandbox.run` as a task start plus stricter rules for
   values (`sema/sandbox.rs`).
2. The lowering emits one host call, `sandbox::__aura_call`, with the limits,
   the function, a tuple of arguments, and a description of the types that
   `mir_sandbox.rs` fills in once every class of the program is known.
3. `supervisor.rs` starts the program again with one socket and sends the
   limits, the arguments and the function's name.
4. `child.rs` limits its own process, then runs the function. In native code
   the wrapper around `main` does this, and in `aura run` the interpreter.
5. The supervisor reads the result with `codec.rs` and turns the way the
   process ended into a `sandbox.Error`.

`aura run --sandbox` uses steps 3 to 5 with the whole program as the function.

## Who Holds What

| Limit | Linux | macOS |
| --- | --- | --- |
| files | Landlock | Seatbelt |
| processes, network, other system calls | system-call filter | Seatbelt |
| memory | `RLIMIT_AS`, before the memory is used | the supervisor watches, after |
| CPU and elapsed time | the supervisor | the supervisor |
| connections | the supervisor connects and passes the socket | the same |
| output | `output.rs` carries it from pipes | the same |
| the end of the caller | a signal from the system | `guard.rs`, a process that waits for it |

## Gaps Left

- Windows.
- File metadata stays visible on both systems, and `/proc` does on Linux when a
  call may read `/`.
- macOS does not count mapped files or purgeable memory.
- The search for a host name runs in the caller and cannot be stopped. The
  number of such threads is bounded.
- The compiler and the solver run outside the sandbox.
- No limit on bytes written.
- Exit status 86 means that memory ran out, so a program that exits with it gets
  the wrong message.
