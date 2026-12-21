# To trap or not to trap

You now have two ways for a function to fail. It can trap, which ends the current call
with a diagnostic, or it can return `Result.Err`, which hands the problem to
its caller. Neither is better in general. Each one makes a different promise,
and choosing well is mostly a matter of asking one question about the failure:
whose mistake is it?

If the failure means the program itself is wrong, it should trap. If the
failure comes from the world the program lives in, such as a person, a file,
the network, or another service, it should be a `Result`. The rest of this
section works through that rule with the settings loader and shows where the
edges are.

## Mistakes in the world are values

Everything a user can put in a settings file is something our loader has to
expect. A missing `=`, a misspelled number, a forgotten key: none of these mean
our code is wrong, and all of them will happen. That's why Listing 9-6 turns
each one into a `ConfigError`. The caller can print it, log it, or fall back to
defaults, and the program keeps whatever state it had.

The same goes for anything that crosses the program's edge. Aura's own
libraries follow this rule. Reading a file returns `Result[str, io.Error]`,
because files go missing on working systems. Spawning a process, opening a
socket, and parsing JSON all return typed results. Even timeouts and
cancellations in the concurrency APIs come back as values you match on, not as
traps. If the standard library had to guess what your program wanted when a
file was missing, it would guess wrong for half its callers, so it doesn't
guess.

There's a second reason to keep input checks out of assertions. Aura never
strips `assert`, so an assertion would technically catch bad input in every
build. But a trap is a bad way to tell a user they made a typo. It prints a
diagnostic aimed at a programmer, names a line of *our* source, and exits with
status 1 as though the program crashed. A `ConfigError` lets us say "line 2:
expected `key = value`" and exit with a status we chose.

## Mistakes in the program are traps

Now consider the other side. Suppose the loader also checks that `workers` is
between 1 and 64, and reports `ConfigError.OutOfRange` otherwise. Once the
loader has done that, a `Settings` value with zero workers can only exist if
some code built one without going through the loader. That's a bug, and a bug
is exactly what a trap is for:

```aura verify-fail:AU5101
enum ConfigError:
    OutOfRange(str, int64)

class Settings:
    port: int64
    workers: int64

def checked_workers(workers: int64) -> Result[int64, ConfigError]:
    if workers < 1 or workers > 64:
        return Result.Err(ConfigError.OutOfRange("workers", workers))
    return Result.Ok(workers)

def share(budget: int64, settings: Settings) -> int64:
    assert settings.workers >= 1, "Settings.workers is checked when settings are loaded"
    return budget // settings.workers

def main():
    print(checked_workers(0))
    match checked_workers(4):
        case Result.Ok(workers):
            settings = Settings(port=9000, workers=workers)
            print(share(1000, settings))
        case Result.Err(error):
            print(error)
```

<span class="caption">Listing 9-7: Validate at the edge with `Result`, then state the invariant with `assert`</span>

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
Result.Err(ConfigError.OutOfRange(workers, 0))
250
```

We ran it with `--no-verify` because a plain `aura run` refuses this
program. It proves every `assert` before it starts, and it can't prove this
one: nothing in the code tells the verifier that every `Settings` went
through `checked_workers`. That gap is real, and we'll close it in a moment.

`checked_workers` is the edge, so it returns a `Result`. `share` sits inside
the program, where the check has already happened, so it asserts. Giving
`share` a `Result[int64, ConfigError]` return type would be a mistake: every
caller would have to handle an error that can't happen, and sooner or later
someone would handle it with a `match` arm that does nothing. The assertion
says something truer. It tells the reader what `share` relies on, and if a
later change breaks that, the trap will name `share` and the message will say
where the guarantee was supposed to come from.

The same reasoning applies to the operations that trap on their own. An index
out of range, a division by zero, an integer overflow: when these happen, the
code made an assumption that wasn't true. Aura traps on them because returning
a `Result` from every `+` and every `[i]` would bury real errors under
impossible ones.

## Proving the bug is absent

The assertion in `share` is a claim about the whole program: no code anywhere
builds a `Settings` with fewer than one worker. An `assert` tests that claim
each time `share` runs. `aura verify`, which we used in [the first
section](/book/ch09-01-traps#proving-a-trap-cannot-happen), can prove it once
for every run, if we attach the claim to the type it's about. A class
`invariant` is a condition that every object of the class satisfies:

*Filename: src/main.au*

```aura
enum ConfigError:
    OutOfRange(str, int64)

class Settings:
    port: int64
    workers: int64
    invariant 1 <= self.workers and self.workers <= 64

def share(budget: int64, settings: Settings) -> int64:
    return budget // settings.workers

def plan(budget: int64, workers: int64) -> Result[int64, ConfigError]:
    if workers < 1 or workers > 64:
        return Result.Err(ConfigError.OutOfRange("workers", workers))
    settings = Settings(port=9000, workers=workers)
    return Result.Ok(share(budget, settings))

def main():
    print(plan(1000, 0))
    print(plan(1000, 4))
```

<span class="caption">Listing 9-8: The worker range as a class invariant, with no assertion left in `share`</span>

```console
$ aura run src/main.au
Result.Err(ConfigError.OutOfRange(workers, 0))
Result.Ok(250)
$ aura verify src/main.au
verified src/main.au: 4 of 4 checks proved in 3 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

`plan` is the edge now. It takes a worker count that could be anything,
returns `OutOfRange` for the bad ones, and only then builds a `Settings`. The
verifier proves that the constructor call keeps the invariant, because the
`if` above it has already returned for every count outside 1 to 64. In
`share` it assumes the invariant, as it would a `requires`, and that's enough
to prove the division: the divisor isn't zero, and it isn't the `-1` that
overflows. `share` no longer needs to defend itself, because a `Settings`
with zero workers can't be built.

To see what the proof is worth, lose half of the range test. Suppose an edit
leaves `plan` with `if workers > 64:`.

```console
$ aura verify src/main.au
error[AU5101]: cannot prove class invariant holds: `1 <= self.workers and self.workers <= 64`
 --> src/main.au:15:5
   |
15 |     settings = Settings(port=9000, workers=workers)
   |     ^
  = note: in `plan` (class invariant check)
  = note: counterexample: budget = 0, workers = 0
verified src/main.au: 3 of 4 checks proved in 3 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The report names the constructor call and an input that breaks it. The
division in `share` is still proved, so the mistake shows up where the bad
`Settings` would be made, not three calls later where it would be divided
by. An invariant is checked when the program runs too: with this edit,
`plan(1000, 0)` stops with `AU4009`, naming the invariant that failed.

There's one limit to know about today. The verifier doesn't carry a class
invariant through a `Result` or an optional value. If `plan` returned a
`Result[Settings, ConfigError]` and `main` matched the `Settings` out to pass
to `share`, that call would be reported as unproved, although the invariant
was proved where the object was built. Keeping the construction and the use
on the same side of the `Result`, as `plan` does, avoids the report.

## When you know more than the compiler

Sometimes the types say a call can fail and you know it can't. `parse_int64`
returns a `Result` whatever you pass it, even a constant you wrote yourself.
Aura has no `unwrap` method to say "I'm sure, trap if I'm wrong", so you write
that intent out with a `match` and an assertion in the branch that shouldn't
happen. Our first try is missing something:

```aura check-fail:AU1101
DEFAULT_PORT = "9000"

def parse_constant(text: str) -> int64:
    match parse_int64(text):
        case Result.Ok(value):
            return value
        case Result.Err(message):
            assert false, f"built-in constant `{text}` is not a number: {message}"

def main():
    print(parse_constant(DEFAULT_PORT))
```

```console
$ aura check src/main.au
error[AU1101]: function `parse_constant` is missing a return
 --> src/main.au:3:1
  |
3 | def parse_constant(text: str) -> int64:
  | ^
```

The checker treats `assert` as a statement that can fall through, even when its
condition is the literal `false`, so it sees a path through the `Err` branch
that never returns an `int64`. Adding `return 0` after the assertion satisfies
it. That line never runs, but writing it keeps the rule simple: only `return`
ends a function.

That gets past `aura check`, but `aura run` proves every `assert` before it
starts, and `assert false` can only be proved if the verifier can show the
`Err` arm never runs. It doesn't know what `parse_int64` makes of a string,
so it can't. We are the ones who know the text is a constant we wrote, and
that is exactly what `@trusted` is for. Add a line above the function:

```aura fragment
@trusted("the text is a constant written in this program")
```

Now `aura run` accepts the program, and the `assert` still runs every time.
Changing the constant to `"9OOO"` shows what the trap looks like:

```console
$ aura run src/main.au
error[AU4001]: built-in constant `9OOO` is not a number: invalid digit found in string
 --> src/main.au:9:13
  |
9 |             assert false, f"built-in constant `{text}` is not a number: {message}"
  |             ^
  = note: Aura call chain (innermost first): parse_constant at 4:1 -> main at 12:1
```

Use this sparingly, and only when the input really is under your control. If
the text could ever come from a file or a user, it belongs in a `Result`.

## Examples, prototypes, and tests

There are three places where trapping freely is fine. In a short example,
careful error handling can hide the idea being shown, so the example might
index a list without checking it. In a prototype, you often don't know yet how
a failure should be handled, and a trap marks the spot clearly. When you come
back to make the program solid, searching for `assert` and for direct indexing
gives you the list of places to decide.

Tests are the third place, and there trapping is the whole mechanism. A failed
`assert` in a test is how the test reports failure, as [Chapter
11](/book/ch11-00-testing) shows. Tests also push in the other direction,
though. When a trap is part of the contract, a test can call the function
through `control.recover` and assert on the diagnostic code in the `Err`
arm. For an expected error, call the function directly and match on its
`Result`. That lets the test use the same error type as the caller.

## A few rules of thumb

When you're unsure, these questions usually settle it:

1. Could this failure happen while the program is working correctly, because of
   something outside it? Return a `Result`.
2. Would a caller ever want to react differently to different failures? Give
   the error an enum type, not a `str`.
3. Can the failure happen only if some code in this program is wrong? Trap.
   State the assumption as a `requires` clause or a class `invariant` so
   `aura verify` can prove that no caller breaks it, and use an `assert` with a
   message for what a contract can't say.
4. Is a missing value normal and not an error at all? Return `T | None`, or, for collection lookups, use the `Lookup` that `get` gives you.

One more rule keeps errors from slipping away. A `Result` can't simply be
dropped. Calling a function that returns `Result[None, str]` and ignoring what
comes back is an error:

```aura check-fail:AU2018
def save(path: str) -> Result[None, str]:
    return Result.Err(f"disk full while writing {path}")

def main():
    save("settings.conf")
    print("saved")
```

```console
$ aura check src/main.au
error[AU2018]: this `Result[None, str]` is never used, so an error would go unnoticed
 --> src/main.au:5:5
  |
5 |     save("settings.conf")
  |     ^
  = help: handle it with `match` or `try`, or discard it on purpose with `_ = ...`
```

Without this rule the program would print `saved` and the error would vanish
without a word. Usually the fix is to `match` on the result or pass it on with
`try`. When you really don't care whether the call worked, say so with
`_ = save("settings.conf")`. The `_ =` costs three characters and tells the
next reader that ignoring the error was a decision, not an oversight.

## Summary

At a trap, Aura runs cleanup and reports a diagnostic with the code,
location and call chain. The task ends unless a call to `control.recover`
contains the failure. A trap means the program has a bug, and `aura verify`
proves that a given trap can't happen, or shows an input that causes it. A
`Result[T, E]` is an ordinary value that carries either a success or
an error. The compiler makes you look inside it before using the success,
`match` makes you handle both cases, and `try` passes an error up to the
caller, changing its type only through a `From` conversion you wrote. A small
enum like `ConfigError` lets callers act on errors without parsing messages,
and `Lookup` separates "not there" from "there, but `None`".

You've seen generic types several times now without our stopping to explain
them: `Result[T, E]` works for any `T` and `E`, `Lookup[T]` for any `T`, and
`From` is a trait. [Chapter
10](/book/ch10-00-generics-traits-conversions) explains how to write generic
code of your own, how traits describe what a type can do, and how Aura converts
between types without ever doing it behind your back.
