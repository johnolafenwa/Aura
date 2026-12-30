# Running code in a sandbox

`checkup` trusts everything it runs. That is fine while we write every check
ourselves, but health checkers tend to grow plug-ins, and sooner or later
somebody's plug-in will loop for ever, or fill the memory, or tidy up a
directory it should have left alone. We would like to run a function and know
in advance how much damage it can do.

A trap boundary such as `control.recover`, from
[Chapter 9](/book/ch09-01-traps), does not get us there. It catches a function
that fails. It cannot stop one that never finishes, and it cannot take away
access to files. For that, the function needs a process of its own, because a
process is the thing an operating system knows how to limit.

## A function with limits

`sandbox.run` takes the limits, then the function, then its arguments. It
starts a process, runs the function there, and brings the result back:

<<< ../../examples/sandbox/run_function.au{aura}

<span class="caption">Listing 16-25: Three functions under the same limits</span>

```console
$ aura run examples/sandbox/run_function.au
3 words
true
the search used all its CPU time
still running
```

`word_count` behaves like an ordinary call that happens to return a `Result`.
`read_file` is more interesting. We never said it could not read
*/etc/passwd*. We only left files out of the limits, and whatever the limits
do not mention is refused. That default is the point of the design: a list of
things to forbid is only as good as our imagination, while a list of things to
allow can be read in one glance.

`search` never returns. After half a second of CPU time the system ends its
process, and our `match` receives `OutOfCpu`. The last line shows what we came
for. The program that asked for the search is still running.

To let a function do real work, name what it needs. A plug-in that reads its
settings and calls one service would get this:

```aura
import sandbox

def check_service(name: str) -> bool:
    return name.len() > 0

def main() -> None:
    limits = sandbox.Limits(
        cpu=2s,
        wall=10s,
        read=["/etc/hosts"],
        net=["status.example.com:443"]
    )
    print(sandbox.run(limits, check_service, "billing"))
```

`cpu` counts the time the function spends computing, and `wall` counts the
time on the clock. You usually want both, because a function that sleeps uses
no CPU time at all.

## What can cross

The function runs in another process, so it shares nothing with us. Its
arguments are copied in and its result is copied out, which means they have to
be plain data: numbers, text, collections, and classes and enums made of them.
Suppose we try to hand over a queue:

<<< ../../crates/aura-compiler/tests/fixtures/check-fail/sandbox_run_queue_argument.au{aura}

The compiler stops us before anything runs:

<<< ../../crates/aura-compiler/tests/fixtures/check-fail/sandbox_run_queue_argument.diag{text}

A queue is a handle to memory in our process, and the other process has no way
to reach it. The same goes for open files, sockets and closures. This is less
of a restriction than it sounds, because a function that takes data and returns
data is also the easiest kind to test.

## A whole program

Sometimes the code you doubt is not a function but a program, perhaps one
that an agent wrote a minute ago. `aura run --sandbox` puts the same limits
around all of it:

```console
$ aura run --sandbox --memory 512MB --wall 30s --read data report.au
```

A package can keep its limits in *Aura.toml* under `[sandbox]`, so the command
stays short and the limits are reviewed along with the code. Limits on time and
memory apply at once. Access is different, because a stranger's package would
happily ask for all of it, so Aura grants what the file asks for only when you
add `--package-grants`. For the same reason the build stays off the network, and
a package that brings C libraries is refused until you pass `--allow-ffi`.

## A function that an agent wrote

A limit tells us what code cannot do. It says nothing about whether the answer
is right. For a function that an agent writes, we would like both, and a
contract gives us the other half.

Suppose an agent writes the function that decides a refund. We keep the
contract in a function of our own, and call the agent's code from it:

```aura fragment
def checked(paid: int64, refunded: int64, requested: int64) -> int64:
    requires 0 <= refunded and refunded <= paid
    requires requested >= 0
    ensures 0 <= result and result <= paid - refunded and result <= requested
    ensures result == requested or result == paid - refunded
    return tool.refund(paid, refunded, requested)
```

The agent writes `tool.refund` with a contract of its own, and it is free to
write a poor one. That does it no good, because the verifier has to prove our
`ensures` from whatever the agent promised. If the promise is too weak, the
proof of `checked` fails. Once everything is proved, we pass `checked` to
`sandbox.run` like any other function.

*examples/agents/proved_tools* in the repository is this idea as a whole
program. It asks an agent for code, sends each failed proof back with inputs
that show the problem, and builds the tool only when nothing is left open. Its
demo replays recorded attempts:

```console
$ aura run examples/agents/proved_tools/src/main.au -- demo examples/agents/proved_tools /tmp/proved-tools
```

One of those attempts is worth a look. It is proved, and it never returns when
the text is empty. A proof speaks about the values a function returns, so a
function that returns nothing breaks no promise. The sandbox stops it when its
CPU time runs out, and that is why we want both.

## Only the time

A process takes about 3 ms to start on Linux and 20 ms on macOS. That is
nothing next to a plug-in and far too much for a small step inside a loop. When
time is all you want to limit, `control.budget` does it inside the task you are
in:

<<< ../../examples/sandbox/time_budget.au{aura}

<span class="caption">Listing 16-26: Giving up on a call that takes too long</span>

```console
$ aura run examples/sandbox/time_budget.au
111 steps
AU4012: the call used more time than its budget of 100ms
```

It is `control.recover` with a deadline. The function shares our memory and
our files, so a budget protects us from slow code and nothing more.

## How far to trust it

A sandbox is only as strong as the system beneath it. Linux holds every limit
in this section. macOS holds all of them except memory: a program can go past
its memory limit before it is stopped, so Aura refuses that limit there until
you accept it with `allow_partial=true`. On Windows a sandbox returns an
`Unsupported` error and runs nothing.

Sandboxes are also new. A first security review found holes, which are closed
now, and it would be rash to call it the last. Use them against mistakes, which
is what most bad code turns out to be. Do not make one the only wall between a
stranger's program and your machine.

Two habits help. Give the function a directory of its own to write in, because
whatever opens those files next will trust what it finds. And look at a result
before acting on it: the compiler vouches for its type, not for its values.
The [Sandbox Module](/manual/sandbox) page has every limit, every error and
the table of what each system enforces.

## Summary

`checkup` started as a program that echoed a text file and ends as a tool you
could run from cron or CI. Along the way you have used each of Aura's modules
for the outside world. `fs` reads and writes files, with `with` closing
handles and the temporary-file-and-rename recipe keeping readers from ever
seeing half a report. `process` runs commands from an explicit argv with no
shell in between, captures their output, talks to live children through pipes,
and supervises children with restart policies. `net` serves HTTP and TCP,
keeping each socket on the task that opened it, and adds datagrams,
WebSockets, local sockets, and TLS for the conversations that HTTP does not
fit. `http` calls other services, reads their answers whole or as a stream,
and `control.retry` tries again when they stumble. `json` turns documents into
your own types and back, with errors that point at a field. And `sandbox` runs
the code you are less sure about where it can do little harm.

The same three rules held throughout: failures are `Result` values with
specific error types, resources live in `with` blocks, and every wait has a
timeout. They are the reason `checkup` can tell "the command failed" from
"the command never started" from "the command is stuck", and why it leaves no
processes or open files behind on any path out. The full contracts are in the
Manual pages for [I/O](/manual/io), [the filesystem](/manual/filesystem),
[processes](/manual/process), [networking](/manual/network),
[HTTP](/manual/http), [JSON](/manual/json), and
[sandboxes](/manual/sandbox).

So far we have run everything with `aura run`. In the next chapter we will
build `checkup` into a native binary you can copy to another machine, step
through it in a debugger, and look at what Aura code costs when it runs.
