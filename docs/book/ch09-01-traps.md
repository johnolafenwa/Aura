# Traps: failures that stop a task

Our settings loader starts out with a hopeful view of its input. Every line of
a settings file should look like `port = 9000`: a key, an equals sign, a value.
So the first version splits each line on `=` and takes the two halves. Create a
file called `src/main.au` (in a new package from `aura new settings`, or
anywhere you like) and type this in:

*Filename: src/main.au*

```aura verify-fail:AU5104
def parse_line(line: str) -> (str, str):
    parts = line.split("=")
    return (parts[0].trim(), parts[1].trim())

def main():
    lines = ["port = 9000", "workers = 4", "verbose"]
    for line in lines:
        (key, value) = parse_line(line)
        print(f"{key} -> {value}")
    print("loaded")
```

<span class="caption">Listing 9-1: A settings parser that assumes every line contains `=`</span>

The third line, `verbose`, is the kind of thing people write in settings files
all the time: a flag with no value. The program compiles, because nothing about
it is wrong as far as types and ownership go. The verifier would object, and in
a new package `aura run` asks it first, but this section is about what happens
when nothing stops a failure before the run. So we'll pass `--no-verify`, which
skips the proof for one command. We'll come back to the verifier
[at the end of this section](#proving-a-trap-cannot-happen).

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
port -> 9000
workers -> 4
error[AU4003]: list index `1` is out of bounds for length `1`
 --> src/main.au:3:36
  |
3 |     return (parts[0].trim(), parts[1].trim())
  |                                    ^
  = note: Aura call chain (innermost first): parse_line at 1:1 -> main at 5:1
```

The first two lines worked. On the third, `"verbose".split("=")` produced a
list with one element, and `parts[1]` asked for a second one. Aura stopped the
program right there. This is a *trap*: a runtime failure that ends the current
task immediately. `loaded` never printed.

## Reading a trap

The diagnostic has the same shape as the compiler errors you've already met,
and it's worth reading line by line.

The header, `error[AU4003]: list index `1` is out of bounds for length `1``,
gives the code and a sentence with the actual values involved. Every runtime
diagnostic has a code in the `AU4xxx` range. `AU4003` is the code for bounds
and lookup failures; the [Manual](/manual/diagnostics) lists every code.
Because the message includes both the index and the length, you often know what
went wrong before you look at the source.

The `-->` line and the snippet under it point at the exact spot: line 3, column
36, the `1` inside `parts[1]`. The caret marks the operation that failed, not
the start of the statement.

The last line is the call chain. It reads innermost first: the trap happened in
`parse_line`, which is defined at line 1, and `parse_line` was called from
`main`, defined at line 5. In a small program that's obvious. In a program with
forty functions, the call chain is how you find the route the bad value took.
These are Aura frames only. You won't see interpreter internals or generated
code in them, and a native binary built with `aura build` reports the same
frames as `aura run`.

Notice also what happened to the output. The two lines printed before the trap
are still there. Aura writes program output to standard output and the
diagnostic to standard error, and it doesn't throw away output that was already
produced. If we hide standard error, we can see the exit status the shell gets:

```console
$ aura run --no-verify src/main.au 2>/dev/null; echo $?
port -> 9000
workers -> 4
1
```

The final `1` comes from `echo $?`. An unhandled trap in the main task
gives the program exit status 1, so a shell script can detect the failure.

## What traps

Index errors aren't the only failures that trap. Every one of the following
produces a diagnostic. An unhandled trap ends the current task.

Integer arithmetic is checked. If a result doesn't fit its type, Aura traps
with `AU4002` instead of wrapping around:

```aura verify-fail:AU5101
def main():
    mut retries: int8 = 125
    for attempt in range(5):
        retries += 1
    print(retries)
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
error[AU4002]: integer value `128` does not fit in `int8`
 --> src/main.au:4:9
  |
4 |         retries += 1
  |         ^
  = note: Aura call chain (innermost first): main at 1:1
```

C would quietly turn `128` into `-128` here, and Python would quietly grow the
integer. Aura does neither, because a counter that silently changes sign is a
bug that surfaces far from where it happened.

Dividing by zero traps with `AU4004`:

```aura verify-fail:AU5101
def share(budget: int64, workers: int64) -> int64:
    return budget // workers

def main():
    print(share(1000, 4))
    print(share(1000, 0))
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
250
error[AU4004]: division by zero
 --> src/main.au:2:12
  |
2 |     return budget // workers
  |            ^
  = note: Aura call chain (innermost first): share at 1:1 -> main at 4:1
```

A few other operations trap for the same reason: they were asked to do
something impossible with the values they were given. Reading a dictionary key
that isn't there with `settings["timeout"]` traps with `AU4003`. A numeric
conversion with `as` that doesn't fit, such as `5000000000 as int32`, traps
with `AU4002` (we'll look at conversions closely in [Chapter
10](/book/ch10-00-generics-traits-conversions)). And an assertion that turns
out to be false traps with `AU4001`, which brings us to the one trap you write
on purpose.

## Assertions

An `assert` statement states something that must be true for the program to
continue. If the condition is `false`, the task traps at the `assert`. Let's
say `share` should never be called with zero workers, and we want the program
to say so clearly rather than failing inside the division:

```aura verify-fail:AU5101
def share(budget: int64, workers: int64) -> int64:
    assert workers > 0, f"share() needs at least one worker, got {workers}"
    return budget // workers

def main():
    print(share(1000, 0))
```

The verifier asks about an `assert` as it does about an index, and a plain
`aura run` refuses a program whose `assert` can be false. With the proof
skipped, the assertion traps:

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
error[AU4001]: share() needs at least one worker, got 0
 --> src/main.au:2:5
  |
2 |     assert workers > 0, f"share() needs at least one worker, got {workers}"
  |     ^
  = note: left = 0
  = note: right = 0
  = note: Aura call chain (innermost first): share at 1:1 -> main at 5:1
```

The message after the comma became the diagnostic's message. Without one, the
message is `assertion failed`. The two `note` lines are something the compiler
added for us: when the condition is a single comparison such as `workers > 0`,
a failed assertion reports the value on each side. Here `left` is `workers` and
`right` is the literal `0`. You'll come to rely on this in tests, where seeing
the actual value saves you from adding a `print` and running again. [Chapter
11](/book/ch11-00-testing) has more on how those values are reported.

The message is evaluated only when the assertion fails. So you can build an
expensive message, or call a function to describe the state, and pay for it
only on the failure path:

```aura
def explain(workers: int64) -> str:
    print("building the message")
    return f"bad worker count {workers}"

def main():
    workers = 4
    assert workers > 0, explain(workers)
    print("ok")
```

This prints only `ok`. The condition was true, so `explain` never ran.

The condition has to be a `bool`. If you're coming from Python you might write
`assert workers` to mean "workers is not zero", and Aura won't accept it:

```aura check-fail:AU2002
def share(budget: int64, workers: int64) -> int64:
    assert workers, "share() needs at least one worker"
    return budget // workers
```

```console
$ aura check src/main.au
error[AU2002]: `assert` condition must have type `bool`, found `int64`
 --> src/main.au:2:5
  |
2 |     assert workers, "share() needs at least one worker"
  |     ^
  = help: Aura has no implicit truthiness; compare the value explicitly, for example `value != 0`
```

Aura has no truthiness anywhere in the language, so `assert` is no exception.
Write the comparison you mean.

One more property of assertions matters a great deal: Aura never removes one
that might fail. There's no release mode, optimization flag, or environment
variable that strips assertions out, the way `python -O` does. The only way
an `assert` leaves a program is `aura build --remove-proved-checks`, and it
removes only the ones the verifier has proved can never be false, which could
never have trapped anyway. Every other `assert` you write runs in every
build. That makes assertions trustworthy for checking your own program's logic,
and it also means they are the wrong tool for checking input from the outside
world, as we'll see in [To trap or not to trap](/book/ch09-03-to-trap-or-not).

## Proving a trap cannot happen

Every trap so far has had the same cause: the program reached a line with
values that line can't handle. A trap tells you so after the fact, in a run
that happens to get there. Aura also lets you ask ahead of time. `aura verify`
uses an SMT solver, a program that answers logic questions, to prove that the
checks in a program can never fail, whatever the input, and it reports each
check it can't prove. [Section 11.4](/book/ch11-04-contracts-and-proofs)
covers it in full. Let's point it at the first version of `share`, the one
with no assertion:

```aura verify-fail:AU5101
def share(budget: int64, workers: int64) -> int64:
    return budget // workers

def main():
    print(share(1000, 4))
    print(share(1000, 0))
```

```console
$ aura verify src/main.au
error[AU5101]: cannot prove integer result in range
 --> src/main.au:2:12
  |
2 |     return budget // workers
  |            ^
  = note: in `share` (overflow check)
  = note: counterexample: budget = -9223372036854775808, workers = -1
error[AU5101]: cannot prove divisor is not zero
 --> src/main.au:2:12
  |
2 |     return budget // workers
  |            ^
  = note: in `share` (division by zero check)
  = note: counterexample: budget = 0, workers = 0
verified src/main.au: 0 of 2 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The program didn't run. The verifier read `share` and found two ways it can
trap, each with a *counterexample*: inputs that make the check fail. The
second is the trap we already know, a divisor of zero. The first is one we
never thought to try. An `int64` has one more negative value than positive
ones, so dividing the lowest `int64` by `-1` gives a number that doesn't fit,
and `//` traps with `AU4002`. No run of ours would have found that.

Both failures come from worker counts that make no sense, so the fix is to
say what a worker count is. A `requires` clause at the top of a function body
states a condition every caller must meet:

*Filename: src/main.au*

```aura verify-fail:AU5101
def share(budget: int64, workers: int64) -> int64:
    requires workers > 0
    return budget // workers

def main():
    print(share(1000, 4))
    print(share(1000, 0))
```

<span class="caption">Listing 9-2: `share` states what it needs from its caller</span>

```console
$ aura verify src/main.au
error[AU5101]: cannot prove `requires` of `share` holds: `workers > 0`
 --> src/main.au:7:5
  |
7 |     print(share(1000, 0))
  |     ^
  = note: in `main` (requires check)
verified src/main.au: 3 of 4 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Inside `share`, both checks are now proved, because a function may assume its
own `requires`: with `workers` above zero there is no zero divisor and no
`-1`. The one failure left is in `main`, at the call that passes zero. The
bug has moved from the division to the caller that causes it, which is where
we'd want to read about it. Delete that call and the report is clean:

```console
$ aura verify src/main.au
verified src/main.au: 3 of 3 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

This report is also why `aura run` refuses to start Listing 9-2: it runs the
verifier first, and a `requires` that isn't proved at some call stops the
build, as the unproved `assert` did earlier. A `requires` clause is also
checked when the program runs. A caller the verifier never saw, in another program that imports `share`, stops with
`AU4009` at the clause instead of `AU4004` inside the division. Compare this
with the `assert` version above. The assertion finds a bad call when it
happens. The proof shows there is no bad call to find.

That is how to think about traps for the rest of this chapter. A trap means
the program has a bug, and a proof is how you show the bug isn't there. The
verifier treats every operation in [What traps](#what-traps) as a check to
prove, so it reports the `retries += 1` overflow above as well. It doesn't
model every library call, and where it knows nothing about a value it says the
check is unproved, so an unproved check is a place to look, not always a bug.

## What happens when a task traps

By default a trap stops the task it happens in. It doesn't stop instantly, though: before
the task ends, Aura runs any cleanup that the task had registered with `with`.
Here's a lock file that has to be removed however the block ends:

```aura verify-fail:AU5104
class Lockfile:
    path: str

    def __exit__(mut self) -> None:
        print(f"removing {self.path}")

def main():
    lines = ["port = 9000", "verbose"]
    with lock = Lockfile(path="settings.lock"):
        print(f"holding {lock.path}")
        parts = lines[1].split("=")
        print(parts[1])
    print("finished")
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
holding settings.lock
removing settings.lock
error[AU4003]: list index `1` is out of bounds for length `1`
 --> src/main.au:12:21
   |
12 |         print(parts[1])
   |                     ^
  = note: Aura call chain (innermost first): main at 7:1
```

`removing settings.lock` printed before the diagnostic, and `finished` never
printed. The `with` block's cleanup ran on the way out, and then the trap ended
`main`. If a cleanup step itself fails during a trap, the original trap stays
the one you see, because that's the failure you need to fix. [Chapter
14](/book/ch14-00-resources-and-cleanup) covers `with` and cleanup order in
full.

When `main` is the task that traps, the whole program ends. A task started
inside a task group is different. A trap ends that task only, and the task that
started it finds out by looking at the result:

```aura verify-fail:AU5104
def value_of(line: str) -> str:
    parts = line.split("=")
    return parts[1].trim()

def main():
    with group = TaskGroup():
        good = group.start(value_of, "port = 9000")
        bad = group.start(value_of, "verbose")
        match good.result():
            case TaskResult.Ready(value):
                print(f"good task: {value}")
            case TaskResult.Error(message):
                print(f"good task trapped: {message}")
            case TaskResult.Cancelled:
                print("good task was cancelled")
            case TaskResult.TimedOut:
                print("good task timed out")
        match bad.result():
            case TaskResult.Ready(value):
                print(f"bad task: {value}")
            case TaskResult.Error(message):
                print(f"bad task trapped: {message}")
            case TaskResult.Cancelled:
                print("bad task was cancelled")
            case TaskResult.TimedOut:
                print("bad task timed out")
    print("main is still running")
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
good task: 9000
bad task trapped: list index `1` is out of bounds for length `1`
main is still running
```

The second task trapped on the same `parts[1]` as before. Its trap became a
`TaskResult.Error` value in `main`, and `main` carried on. This is how a server
keeps running when one request handler hits a bug: the handler's task is the
unit that fails. Don't worry about the task group syntax yet; [Chapter
15](/book/ch15-00-concurrency) explains how tasks work together.

## Recovering a call

Suppose our loader calls a parser supplied by a plug-in. We want to record
which lines the parser failed on and keep reading. We can give the parser
one line at a time with `control.recover`. Let's reuse the first version of
`parse_line` so we can see what happens to its indexing trap.

<<< ../../examples/error_handling/recover.au{aura}

```console
$ aura run examples/error_handling/recover.au
port -> 9000
skipping verbose (AU4003)
workers -> 4
```

We pass the function itself, then the arguments it will receive. The loop
borrows each line, so we clone the string to give the parser an owned copy.
`control.recover` runs it in the current task. When the parser returns its
pair, we receive `Ok(pair)`. When the missing equals sign leads it past the
end of the list, cleanup runs inside the call and we receive `Err(trap)`.
Our loop can inspect the code, message, location and call chain before
moving on to the next line. An earlier print or write still happened.

`aura verify` follows a recovered call too. It proves the `requires`
clauses of the function we pass, and in the `Ok` arm it knows what that
function's `ensures` promises. In the `Err` arm it knows only that the call
trapped.

If we own the parser, a line without an equals sign is something we can
detect and explain to the person who wrote the file. In the next section
we'll give our parser a return type that says exactly what can go wrong.
The [Manual](/manual/failure-recovery) has the rules for passing values
across a recovery call.
