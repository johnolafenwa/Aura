# ADR-0315: A sandboxed call runs in a process of its own

Status: Accepted.

## Context

A program needs to run a function, or a whole program, with a limit on its
memory, time, files and network, and keep going when a limit breaks. Tasks
cannot give that. They share one heap, one set of open files and one set of
rights, and C code in a task can do anything the program can.

## Decision

- `sandbox.run(limits, function, arguments...)` starts the running program
  again as a new process, which runs the function and sends back its result.
  `aura run --sandbox` puts the whole program in one.
- Limits are a list of what is allowed. What they do not name is refused.
- The process limits itself before any of the user's code runs: Landlock and a
  system-call filter on Linux, a Seatbelt profile on macOS. The caller watches
  time from outside, and memory too on macOS.
- The process never opens a connection. It asks the caller, which checks the
  name against `net`, connects, and passes the socket back. Landlock and
  Seatbelt know ports and not host names, and this way the process needs no
  access to a resolver.
- Values cross as data that the receiver checks against the type. The caller
  treats the process as hostile: sizes, tags, text and depth are checked. A
  result type with an `invariant` is refused, since the copy cannot prove it.
- `Transfer` is not enough for a value to cross. It admits handles such as
  `Queue`, which mean nothing in another process.
- A limit that a system cannot hold is an error that names it. A limit held in
  part needs `allow_partial=true`. macOS memory is the only one.
- The call is one runtime function that the interpreter and native code share.

## Alternatives

- **Fork the running process.** Other threads may hold locks at that moment,
  and the child would start with a copy of every secret in memory.
- **Limits inside one process.** Nothing in a process can take rights away from
  C code running in it.
- **WebAssembly for the function.** It holds memory and files on every system,
  but most of the library and all C code would be out of reach.
- **Containers or virtual machines.** They need setup or administrator rights
  that an ordinary program does not have.
- **Skip a limit that a system lacks and print a warning.** A program that
  asked for a limit would run without it.

## Consequences

- A call costs the start of a process: about 3 ms on Linux, 20 ms on macOS.
- The function has fresh module state and only plain data.
- Windows returns `Unsupported`. Job objects and AppContainer can follow.
- A sandbox is not described as safe against hostile code until a security
  review says so.
