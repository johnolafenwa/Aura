# Functions

You have been writing functions since Chapter 1: every program so far has had
a `main`. Functions in Aura look almost exactly like Python functions. You
declare one with `def`, give it a name in `snake_case`, list its parameters in
parentheses, and write the body as an indented block. The difference is that
the types are part of the declaration.

Let's start the temperature program this chapter has been promising. Put this
in `src/main.au`:

*Filename: src/main.au*

```aura
def main():
    print(to_fahrenheit(100.0))
    print(to_fahrenheit(-40.0))

def to_fahrenheit(celsius: float64) -> float64:
    return celsius * 9.0 / 5.0 + 32.0
```

<span class="caption">Listing 3-3: A function that converts Celsius to Fahrenheit</span>

```console
$ aura run src/main.au
212.0
-40.0
```

`main` calls `to_fahrenheit` before the file defines it, and that's fine.
Aura reads the whole module before it checks any of it, so functions can
appear in any order and call each other freely. Unlike Python, there is no
need to put helpers above the code that uses them.

## Parameters

`to_fahrenheit` has one parameter, `celsius`, of type `float64`. Every
parameter must have a type. If you leave it out, the code doesn't even parse:

```aura check-fail:AU1101
def to_fahrenheit(celsius):
    return celsius * 9.0 / 5.0 + 32.0
```

```console
$ aura run src/main.au
error[AU1101]: expected Colon, found RParen
 --> src/main.au:1:26
  |
1 | def to_fahrenheit(celsius):
  |                          ^
```

The parser expected a `:` and a type after `celsius`, and found the closing
parenthesis instead. Inside a function, the compiler is happy to work out the
types of your bindings, but at the edges of a function it wants them written
down. This is a deliberate design decision. A function's signature is its
contract with every caller: if you can read the signature, you know what to
pass and what you'll get back, without reading the body. It also means the
compiler can check each function on its own. A mistake inside one function
produces an error in that function, rather than an error in some caller three
files away whose types were inferred from it.

The types are checked at every call:

```aura check-fail:AU2002
def to_fahrenheit(celsius: float64) -> float64:
    return celsius * 9.0 / 5.0 + 32.0

def main():
    print(to_fahrenheit(100))
    print(to_fahrenheit("hot"))
```

```console
$ aura run src/main.au
error[AU2002]: argument type mismatch for function `to_fahrenheit`: expected `float64`, found `str`
 --> src/main.au:6:25
  |
6 |     print(to_fahrenheit("hot"))
  |                         ^
```

The call on line 5 was accepted. `100` is an integer literal, but it is being
passed where a `float64` is expected, and `100` can be represented exactly as
a `float64`, so the literal takes that type. That's the same rule we saw with
`whole: float64 = 2` in the last section. It only works for literals; passing
a binding that holds an `int64` would be an error.

## Return values

The `-> float64` after the parameter list is the return type, and `return`
hands a value back to the caller. Aura has no implicit return. A function
that declares a return type must reach a `return` on every path through it.
If you come from Rust, where the last expression is the result, this is an
easy one to trip over:

```aura check-fail:AU2999
def to_fahrenheit(celsius: float64) -> float64:
    celsius * 9.0 / 5.0 + 32.0

def main():
    print(to_fahrenheit(100.0))
```

```console
$ aura run src/main.au
error[AU2999]: function `to_fahrenheit` is missing a return
 --> src/main.au:1:1
  |
1 | def to_fahrenheit(celsius: float64) -> float64:
  | ^
```

The same error catches a subtler mistake, a path through the function that
forgets to return:

```aura check-fail:AU2999
def describe(celsius: float64) -> str:
    if celsius < 0.0:
        return "freezing"
    elif celsius < 25.0:
        return "mild"

def main():
    print(describe(30.0))
```

```console
$ aura run src/main.au
error[AU2999]: function `describe` is missing a return
 --> src/main.au:1:1
  |
1 | def describe(celsius: float64) -> str:
  | ^
```

At `30.0` neither branch matches, and the function would fall off the end. In
Python, it would quietly return `None`, and the caller would find out later,
probably while trying to use that `None` as a string. Aura sees the missing
path at compile time. Adding an `else` branch, or a final `return` after the
`if`, fixes it.

A function with no `->` returns `None`. It can end by running off the end of
its body, or with a bare `return` to leave early:

```aura
def log_reading(celsius: float64):
    if celsius < -273.15:
        print("impossible reading")
        return
    print(f"reading: {celsius}")

def main():
    log_reading(20.0)
    log_reading(-300.0)
    result = log_reading(5.0)
    print(result)
```

```console
$ aura run src/main.au
reading: 20.0
impossible reading
reading: 5.0
None
```

Binding the result of `log_reading` is allowed, though not very useful: it is
the value `None`, which prints as `None`.

### Returning more than one value

To return several values, return a tuple. The return type lists the types of
its elements, and the caller unpacks it:

```aura verify-fail:AU5101
def min_max(readings: list[float64]) -> (float64, float64):
    mut low = readings[0]
    mut high = readings[0]
    for reading in readings:
        low = min(low, reading)
        high = max(high, reading)
    return (low, high)

def main():
    low, high = min_max([18.5, 22.0, 15.25, 19.0])
    print(f"low {low}, high {high}")
```

The function has a gap that we'll close in a moment, so run it without the
proof for now:

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
low 15.25, high 22.0
```

## Saying what a function needs

`min_max` needs something from its caller that the signature doesn't show.
`readings[0]` traps if the list is empty, and we only know that because we
read the body. Let's ask `aura verify`, the command from the last section
that proves a file's checks can't fail or finds an input that breaks one:

```console
$ aura verify src/main.au
error[AU5101]: cannot prove list index in range
 --> src/main.au:2:24
  |
2 |     mut low = readings[0]
  |                        ^
  = note: in `min_max` (index in range check)
  = note: counterexample: len(readings) = 0
error[AU5101]: cannot prove list index in range
 --> src/main.au:3:25
  |
3 |     mut high = readings[0]
  |                         ^
  = note: in `min_max` (index in range check)
  = note: counterexample: len(readings) = 0
verified src/main.au: 0 of 2 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The verifier checks `min_max` for every list a caller could pass, and it
names the one that breaks both reads: a list of length 0. Our `main` never
passes one, but nothing stops the next caller. A function that needs
something from its callers can say so, in a `requires` line at the top of its
body:

*Filename: src/main.au*

```aura
def min_max(readings: list[float64]) -> (float64, float64):
    requires len(readings) > 0
    mut low = readings[0]
    mut high = readings[0]
    for reading in readings:
        low = min(low, reading)
        high = max(high, reading)
    return (low, high)

def main():
    low, high = min_max([18.5, 22.0, 15.25, 19.0])
    print(f"low {low}, high {high}")
```

<span class="caption">Listing 3-4: A `requires` clause states what the caller must provide</span>

```console
$ aura verify src/main.au
verified src/main.au: 3 of 3 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

A `requires` clause is a `bool` expression over the parameters, and it moves
the obligation to the caller. Inside `min_max`, the verifier now assumes the
list is not empty, so both index reads are proved. At each call it proves the
clause instead, which is the third check: `main` passes a list of four
readings. Pass an empty list and `aura verify` reports "cannot prove
`requires` of `min_max` holds" at that call, without running anything.

The other half of a contract is `ensures`, a promise about the value the
function returns, which the clause calls `result`. Our sensor reports tenths
of a degree, from -50.0 to 150.0, so we clamp what it sends before converting:

```aura
def clamp_tenths(tenths: int64) -> int64:
    ensures -500 <= result and result <= 1500
    return min(max(tenths, -500), 1500)

def to_fahrenheit_tenths(tenths: int64) -> int64:
    return clamp_tenths(tenths) * 9 // 5 + 320

def main():
    print(to_fahrenheit_tenths(215))
    print(to_fahrenheit_tenths(99_999))
```

```console
$ aura verify src/main.au
verified src/main.au: 5 of 5 checks proved in 3 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The verifier proves that `clamp_tenths` keeps its promise on every path.
Then, in `to_fahrenheit_tenths`, it uses that promise: the multiplication and
the addition can't overflow for any `tenths` at all, because the clamped
value is at most 1500. It doesn't look inside `clamp_tenths` to learn that.
A caller knows what the `ensures` clause says and nothing more, which is the
same idea as the typed signature, taken one step further: the types say what
kind of value goes in and comes out, and the contract says which values.

### Reading a contract

Contracts are a normal part of writing an Aura function, and from here on
many listings in the book carry them, so it helps to read them the same way
every time. A `requires` line is the caller's job: a condition on the
arguments that every call must keep true. An `ensures` line is the
function's promise: a condition on `result` that holds whenever the function
returns. Both sit at the top of the body, after the docstring if there is one, and a
function can have as many of each as it needs. Here is a small one with both:

```aura
def to_kelvin(celsius: float64) -> float64:
    requires celsius >= -273.15
    ensures result >= 0.0
    return celsius + 273.15

def main():
    print(to_kelvin(21.5))
    print(to_kelvin(-273.15))
```

```console
$ aura run src/main.au
294.65
0.0
```

Read it as a deal. Nothing is colder than absolute zero, so `to_kelvin`
asks its callers never to pass a temperature below -273.15, and in return it
promises a result that is never negative. The verifier proves both sides:
the promise inside `to_kelvin`, using the `requires` as a given, and the
`requires` at each call in `main`.

You don't have to run `aura verify` yourself for contracts to be checked.
`aura run`, `aura build`, and `aura test` prove every `requires` and `ensures`
in the program before they start, along with its other checks, and stop with an
error if one doesn't hold. Add `print(to_kelvin(-300.0))` to `main` and the program never
starts:

```console
$ aura run src/main.au
error[AU5101]: cannot prove `requires` of `to_kelvin` holds: `celsius >= -273.15`
 --> src/main.au:9:5
  |
9 |     print(to_kelvin(-300.0))
  |     ^
  = note: in `main` (requires check)
error[AU5151]: verification stopped the build: 1 function has a check that is not proved at level `strict`
 --> src/main.au:6:1
  |
6 | def main():
  | ^
  = note: function: `main` (failed)
  = note: `aura verify --report` lists each open check; prove it, mark the function `@trusted("reason")`, or pass `--no-verify` for one command
```

We'll use contracts through the rest of the book wherever a function has a
real requirement or promise, often a plain range such as a page count or a
percentage. [Contracts and proofs](/book/ch11-04-contracts-and-proofs) in
Chapter 11 is the full story: how the verifier works, how to prove loops,
and how to set up the solver. The [Manual](/manual/contracts) has every
clause.

## Calling with names and defaults

Arguments can be passed by position, by name, or a mix of the two, and
parameters can have defaults, all as in Python. Listing 3-5 extends the
converter with a unit and a precision option.

*Filename: src/main.au*

```aura
def convert(value: float64, to_unit: str = "F", *, precise: bool = false) -> str:
    result = value * 9.0 / 5.0 + 32.0 if to_unit == "F" else value + 273.15
    if precise:
        return f"{result:.2f} {to_unit}"
    return f"{result:.0f} {to_unit}"

def main():
    print(convert(21.5))
    print(convert(21.5, "K"))
    print(convert(to_unit="K", value=21.5))
    print(convert(21.5, precise=true))
```

<span class="caption">Listing 3-5: Default values and keyword-only parameters</span>

```console
$ aura run src/main.au
71 F
295 K
295 K
70.70 F
```

`to_unit: str = "F"` gives `to_unit` a default, so callers can leave it out.
The `*` in the parameter list makes every parameter after it
*keyword-only*: `precise` can only be passed by name. That's a good habit for
`bool` options in particular, because `convert(21.5, "K", true)` doesn't tell
the reader what `true` means, while `precise=true` does. The compiler enforces
it:

```aura check-fail:AU2004
def convert(value: float64, to_unit: str = "F", *, precise: bool = false) -> str:
    return f"{value} {to_unit}"

def main():
    print(convert(21.5, "K", true))
```

```console
$ aura run src/main.au
error[AU2004]: parameter `precise` of function `convert` is keyword-only
 --> src/main.au:5:30
  |
5 |     print(convert(21.5, "K", true))
  |                              ^
```

The other rules are Python's too, and each mistake has its own message under
the same code, `AU2004`. Positional arguments must come before named ones
("positional arguments must come before named arguments in function
`convert`"). A name must match a parameter exactly, so `unit="K"` is rejected
with "function `convert` has no parameter named `unit`", which catches typos
that Python would only report when the call ran. And leaving out a parameter
that has no default gives "function `convert` is missing required argument
`value`".

Python developers know one trap with defaults: `def f(items=[])` creates the
list once, and every call shares it. Aura evaluates a default afresh on every
call, in parameter order, so that problem can't happen.

## Parameters borrow their arguments

There is one thing about parameters that has no equivalent in Python. Let's
try to write a function that hands back its unit unchanged:

```aura check-fail:AU3002
def unit_name(to_unit: str) -> str:
    return to_unit

def main():
    print(unit_name("F"))
```

```console
$ aura run src/main.au
error[AU3002]: parameter `to_unit` is borrowed; declare it as `own str` to take ownership, or clone the value before consuming it
 --> src/main.au:2:12
  |
2 |     return to_unit
  |            ^
  = related src/main.au:1:15: parameter `to_unit` is borrowed here
  = help: declare the parameter as `own str` when the function should consume it, or call `.clone()` to consume an independent copy
  = fix: replace src/main.au:2:19-2:19 with `.clone()`
```

This is the same kind of error as the one we met in the word counter. A plain
parameter, like `to_unit: str`, *borrows* its argument: the function may read
the string, but the caller still owns it. Returning it would hand the caller
ownership of a string that it already owns, which is the double-ownership
situation Aura exists to prevent. The `help` line gives the two ways out. The
function can return a copy, with `to_unit.clone()`, or it can declare that it
takes ownership of the argument with `to_unit: own str`. A third kind of
parameter, `mut`, lets the function change the caller's value, as
`count_words` did with its dictionary in Chapter 2.

Numbers and booleans don't have this problem, because they are copy values:
returning `celsius` from a function would return a copy of the number.
That's why everything else in this section worked without thinking about
ownership. Choosing between plain, `mut`, and `own` parameters is the heart of
[Chapter 4](/book/ch04-00-understanding-ownership), and it is how an Aura
signature tells you what a function takes and also what it does to it.

## Recursion

A function can call itself:

```aura verify-fail:AU5101
def factorial(n: int64) -> int64:
    if n <= 1:
        return 1
    return n * factorial(n - 1)

def main():
    print(factorial(20))
    print(factorial(21))
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
2432902008176640000
error[AU4002]: integer value `51090942171709440000` does not fit in `int64`
 --> src/main.au:4:12
  |
4 |     return n * factorial(n - 1)
  |            ^
  = note: Aura call chain (innermost first): factorial at 1:1 -> main at 6:1
```

`factorial(20)` fits in an `int64`. `factorial(21)` doesn't, and the overflow
check from the last section stops the program. The call chain in the note is
more interesting now: it lists the functions that were running, innermost
first, so you can see the multiplication failed inside `factorial`, which was
called from `main`.

We found that limit by running the program with the right argument.
`aura verify` reports the same multiplication without a run, with the
counterexample `n = 9223372036854775807`. A recursive function can carry
`requires` and `ensures` like any other, plus a `decreases` clause that
lets the verifier prove the recursion ends. The
[Manual](/manual/contracts#recursive-functions) shows how.

## Lambdas

Sometimes a function is so small that giving it a name is more trouble than
it is worth, usually when you are passing it to something else. A *lambda* is
a function written inline as a single expression, with the same syntax as
Python's. You saw one in the word counter, as the sort key. Here are two
more:

```aura
def main():
    cities = ["Oslo", "Lagos", "Lima", "Reykjavik"]
    print(sorted(cities, key=lambda city: city.len()))
    offset = 273.15
    to_kelvin: def(float64) -> float64 = lambda celsius: celsius + offset
    print(to_kelvin(20.0))
```

```console
$ aura run src/main.au
[Oslo, Lima, Lagos, Reykjavik]
293.15
```

We wrote no types on these lambdas' parameters. Instead, each lambda takes its
types from where it is used. In the call to `sorted`, the compiler knows
`key` receives each element of a `list[str]`, so `city` is a `str`. For
`to_kelvin`, we wrote the type of the binding ourselves:
`def(float64) -> float64` is the type of a function that takes a `float64`
and returns a `float64`. Without that context, there is nothing to work from:

```aura check-fail:AU2002
def main():
    to_kelvin = lambda celsius: celsius + 273.15
```

```console
$ aura run src/main.au
error[AU2002]: lambda parameter types require an expected `def(...) -> ...` context
 --> src/main.au:2:17
  |
2 |     to_kelvin = lambda celsius: celsius + 273.15
  |                 ^
  = help: write the parameter types, as in `lambda (value: int64): ...`, annotate the binding with a `def(...) -> ...` type, or pass the lambda directly to a callback parameter
```

The second lambda also uses `offset`, a binding from the surrounding
function. A lambda that does this is a *closure*: it captures the values it
uses when it is created. Closures, function types, and decorators are covered
in [Chapter 13](/book/ch13-00-closures-and-decorators), along with lambdas that
write their own parameter types and lambdas with an indented body. Until then,
keep lambdas short, and use a named `def` for anything that needs more than one
expression. The [Functions](/manual/functions) page of the Manual has the
complete rules for parameters, defaults, and calls.

Our converter is starting to grow, and a few of its choices deserve a note
for the next reader. That's what comments and docstrings are for.
