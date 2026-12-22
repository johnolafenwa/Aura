# Closures

Let's start from a question we could ask of the log in the last chapter: which
requests were slow? Suppose we already have the durations, in milliseconds, in
a list. Finding the slow ones is a filter, and a list's `filter` method takes a
function that says yes or no for each element.

## Functions are values

We can hand `filter` an ordinary named function:

*Filename: slow.au*

```aura
def is_slow(ms: int64) -> bool:
    return ms > 100

def is_tiny(ms: int64) -> bool:
    return ms < 10

def main():
    durations = [12, 1840, 35, 410, 7]
    print(durations.filter(is_slow))
    check: def(ms: int64) -> bool = is_slow
    print(check(250))
    checks: list[def(ms: int64) -> bool] = [is_slow, is_tiny]
    for keep in checks:
        print(durations.filter(keep))
```

<span class="caption">Listing 13-1: Passing, storing, and calling named functions as values</span>

```console
$ aura run slow.au
[1840, 410]
true
[1840, 410]
[7]
```

Writing `is_slow` without parentheses doesn't call it. It names the function as
a value, which we can pass to `filter`, store in a binding, or put in a list.
The type of that value is written the way the function was declared, with the
body and the name left out: `def(ms: int64) -> bool`. You can use a function
type anywhere a type is allowed, including a parameter, a class field, or a
list's element type as in `checks`.

When you write a function type yourself, you choose how much of that
description to keep. `def(int64) -> bool` leaves the name out, and it accepts
any function that takes one `int64` and returns a `bool`, whatever it calls its
parameter:

```aura
def is_slow(ms: int64) -> bool:
    return ms > 100

def main():
    check: def(int64) -> bool = is_slow
    print(check(250))
```

Aura calls the full description of how a function may be called its
*contract*: the parameter names, their modes and types, any defaults, and the
result. A type with an unnamed slot can only be called positionally, as
`check(250)`, so the name `ms` simply never comes up. If you do write a name,
as in `def(limit: int64) -> bool`, the name becomes part of the contract:
callers may write `check(limit=250)`, so the function you store has to call
its parameter `limit` too, and `is_slow` is rejected with `AU2015`. In practice
you often don't need to write the type at all. `check = is_slow` infers the
complete contract, names and all.

Named functions like these are *thin* function values: a pointer to code, with
nothing else attached. They are copy values, so passing one around never moves
anything, and they can go anywhere a value can go, including across tasks.

## Give A Closure A Statement Body

Suppose we want to remember the slowest duration we've seen so far, from one
call to the next. We can give the update a name and a body with two
statements.

```aura
def slowest_so_far() -> Callable[mut def(int64) -> int64]:
    mut slowest = 0
    def record(ms: int64) -> int64:
        if ms > slowest:
            slowest = ms
        return slowest
    return record


def main() -> None:
    mut record = slowest_so_far()
    print(record(35))
    print(record(1840))
    print(record(410))
```

We get `35`, `1840`, and `1840` again. The declaration of `record` captures
the current value of `slowest`. The assignment updates that capture whenever
a call sees a slower duration. Its return type records that a call needs
mutable access. The caller provides that access with `mut record`.

We can use an ordinary `return` anywhere in a local function. It returns
to the caller of that function. A local function can also call itself
when its captures are shared or it has no captures.

## Capturing the limit

`is_slow` has its limit, 100, written into its body. In a real tool the limit
comes from the user. A named function at module level can't see the local
bindings of `main`, so it has no way to read a `limit` chosen at run time.
This is the job of a closure:

*Filename: slow.au*

```aura
def main():
    durations = [12, 1840, 35, 410, 7]
    limit = 30
    print(durations.filter(lambda ms: ms > limit))
    print(durations.map(lambda ms: f"{ms}ms"))
    print(sorted(durations, key=lambda ms: ms // 1000))
```

<span class="caption">Listing 13-2: Lambdas as callbacks, one of them capturing `limit`</span>

```console
$ aura run slow.au
[1840, 35, 410]
[12ms, 1840ms, 35ms, 410ms, 7ms]
[12, 35, 410, 7, 1840]
```

`lambda ms: ms > limit` is a function value with one parameter, `ms`, and a body
of one expression. The body mentions `limit`, which is not a parameter, so the
lambda *captures* it from the surrounding scope. `map` builds a new list from
each element's result, and `sorted` uses the lambda as a key, here sorting by
whole seconds. The sort is stable, so the four durations under a second keep
the order they had, and only `1840` moves to the end.

An Aura lambda's body is always exactly one expression. There are no statement
bodies and no `return`. When a callback needs more than one step, write a named
function, and pass the closure's captured values to it as arguments; we'll do
that with decorators in the next section.

## Where a lambda's types come from

The lambdas above never say that `ms` is an `int64`. They don't have to,
because each one is passed straight to a method that knows what it will pass
in. Take the lambda out of the call and give it a name, and that context is
gone:

```aura check-fail:AU2002
def main():
    limit = 30
    is_slow = lambda ms: ms > limit
    print(is_slow(150))
```

```console
$ aura check slow.au
error[AU2002]: lambda parameter types require an expected `def(...) -> ...` context
 --> slow.au:3:15
  |
3 |     is_slow = lambda ms: ms > limit
  |               ^
  = help: write the parameter types, as in `lambda (value: int64): ...`, annotate the binding with a `def(...) -> ...` type, or pass the lambda directly to a callback parameter
```

Aura doesn't guess a parameter's type from how the body uses it. `ms > limit`
would work for several numeric types, and a guess that is right today can
become wrong when someone edits the body. So a lambda with parameters needs an
expected function type, either from the callback it is passed to or from an
annotation, or written on the lambda itself in parentheses:
`lambda (ms: int64): ms > limit`. (A lambda with no parameters, such as
`lambda: limit * 2`, can infer its result from the body, because there is
nothing to guess about its inputs.)

Add the annotation the help line suggests:

```aura
def main():
    limit = 30
    is_slow: def(int64) -> bool = lambda ms: ms > limit
    print(is_slow(150))
    print(is_slow(20))
    print(limit)
```

```console
$ aura run slow.au
true
false
30
```

## What a capture does with its value

Notice the last line of that output. `limit` is still usable after the
closure captured it. That's because `limit` is an `int64`, a copy value, and a
lambda without a capture list copies each copy value it uses at the moment the
lambda is created. The closure holds its own 30, independent of the binding
outside.

An owned value can't be copied implicitly, so a lambda captures it by moving it
in. Here is a filter that keeps lines from one service:

```aura check-fail:AU3001
def main():
    service = "db"
    from_service: def(str) -> bool = lambda name: name == service
    print(from_service("db"))
    print(service)
```

```console
$ aura check slow.au
error[AU3001]: use of moved value `service`
 --> slow.au:5:11
  |
5 |     print(service)
  |           ^
  = related slow.au:3:59: value moved into closure here
  = help: pass shared access when ownership is not needed, or call `.clone()` at the move site when an independent value is required
  = fix: replace slow.au:3:66-3:66 with `.clone()`
```

This is the same move error as passing `service` to an `own` parameter, and the
`related` line points at the place inside the lambda where the move happened.
The closure now owns the string, so `main` can't print it.

Aura moves by default, rather than borrowing, because a closure is a value,
and values travel. A closure that borrowed `service` would be tied to the scope
where `service` lives, and it would become invalid the moment that scope ended
if it had been returned or stored somewhere. A closure that owns its captures
can go anywhere. Python makes the other choice, capturing a reference to the
variable, which is why a Python lambda created in a loop famously sees the
loop variable's *last* value. In Aura a capture is taken when the lambda is
created, so that surprise can't happen.

There are two ways to keep `service` usable. The help line offers one: clone
the string, so the closure gets its own copy. The other is to say explicitly
that the closure should borrow, with a *capture list* in square brackets after
`lambda`:

```aura
def main():
    service = "db"
    from_service: def(str) -> bool = lambda [service] name: name == service
    print(from_service("db"))
    print(from_service("api"))
    print(service)
```

<span class="caption">Listing 13-3: Borrowing a capture with an explicit capture list</span>

```console
$ aura run slow.au
true
false
db
```

A capture list names every outer binding the body uses, and the form of each
entry sets how it is captured:

- `name` borrows the binding with shared access, for as long as the closure is
  in use.
- `mut name` borrows it with mutable access, so the closure can change it.
- `own name` copies a copy value or moves an owned one, which is what a lambda
  without a list does.

Once you write a list, it must be complete. A name the body uses but the list
leaves out is an error, and so is a listed name the body never uses. That
keeps the list honest as a description of what the closure touches. A
borrowing closure is tied to the scope of what it borrows, so it can't be
stored in a long-lived place or returned; we'll see the owned alternative for
that shortly.

## Call once, call many, or call and change

What a closure does with its captures when it runs decides how often it can be
called. Aura sorts every closure into one of three *call kinds*.

A closure whose body only reads its captures is *shared*: it can be called any
number of times, through any binding. Every closure we've written so far is
shared.

A closure whose body gives an owned capture away can run only once, because
after the first call it no longer has the value. This one returns its captured
string:

```aura check-fail:AU3001
def main():
    banner = "slow requests"
    take_banner = lambda: banner
    print(take_banner())
    print(take_banner())
```

```console
$ aura check slow.au
error[AU3001]: use of moved value `take_banner`
 --> slow.au:5:11
  |
5 |     print(take_banner())
  |           ^
  = related slow.au:4:11: value moved here
  = help: pass shared access when ownership is not needed, or transfer this non-cloneable value only once
```

The first call moved the string out of the closure and handed it to `print`,
so calling the closure consumed the closure itself, and the second call is a
use after a move. This is a *consuming* closure. It is useful for work that
should happen exactly once, such as handing a finished result to its new
owner, and the compiler guarantees it does happen at most once.

The third kind changes its captures. Here a closure owns a counter and bumps
it on each call:

```aura check-fail:AU3003
class Counter:
    total: int64

    @trusted("an id counter goes up by one per call, far below the int64 limit")
    def bump(mut self) -> int64:
        self.total += 1
        return self.total

def main():
    counter = Counter(total=0)
    next_id = lambda [own counter]: counter.bump()
    print(next_id())
```

```console
$ aura check slow.au
error[AU3003]: a mutable-repeatable closure must be called through a mutable closure place
 --> slow.au:12:11
   |
12 |     print(next_id())
   |           ^
  = help: store the closure in a `mut` local before calling it
```

Calling `next_id` changes the counter it owns, so calling it changes
`next_id`. The rule for that is the one we know from methods: changing a value
requires a `mut` binding. Write `mut next_id = ...` and the closure keeps its
counter between calls:

```aura
class Counter:
    total: int64

    @trusted("an id counter goes up by one per call, far below the int64 limit")
    def bump(mut self) -> int64:
        self.total += 1
        return self.total

def main():
    counter = Counter(total=0)
    mut next_id = lambda [own counter]: counter.bump()
    print(next_id())
    print(next_id())
    print(next_id())
```

<span class="caption">Listing 13-4: A mutable closure that owns its state</span>

```console
$ aura run slow.au
1
2
3
```

The counter moved into the closure when we wrote `[own counter]`, and from then
on it lives in the closure's environment. A Python programmer would build this
with a class or with `nonlocal`; here it is one line, and the `mut` on the
binding tells the reader that calls have an effect.

The `@trusted` line on `bump` is the marker from
[Chapter 11](/book/ch11-04-contracts-and-proofs#every-function-has-a-status).
Nothing in `Counter` says how large `total` can get, so the verifier can't
prove that `self.total += 1` never overflows. An id counter that goes up by
one per call won't get there, and the reason in the marker says so; the
addition is still checked while the program runs.

A closure can also change a binding outside itself, through a `mut` entry in
the capture list. That is a mutable loan, and it follows the same rule as any
mutable loan: while it is live, nothing else may touch the borrowed value.

```aura check-fail:AU3002
def main():
    durations = [12, 1840, 35, 410, 7]
    mut slow: list[int64] = []
    mut keep: def(int64) -> None = lambda [mut slow] ms: slow.append(ms)
    keep(1840)
    print(slow)
    keep(410)
```

```console
$ aura check slow.au
error[AU3002]: cannot read `slow` while mutable view `keep` remains live; use the view instead
 --> slow.au:6:11
  |
6 |     print(slow)
  |           ^
  = related slow.au:4:48: mutable view `keep` starts here
  = related slow.au:7:5: last use of view `keep` keeps this loan live
```

The two `related` lines mark the span of the loan: it starts where the closure
is created and lasts until its last call on line 7. Reading `slow` in the
middle of that span would mean reading a list while something else holds the
right to change it. Finish using the closure first, and the loan ends in time:

```aura
def main():
    durations = [12, 1840, 35, 410, 7]
    mut slow: list[int64] = []
    mut keep: def(int64) -> None = lambda [mut slow] ms: slow.append(ms)
    for ms in durations:
        if ms > 100:
            keep(ms)
    print(slow)
```

```console
$ aura run slow.au
[1840, 410]
```

## Passing closures to your own functions

Built-in callback sites such as `filter`, `map`, and `sorted` accept capturing
closures directly. Your own functions do too. A `def(...)` parameter accepts
any closure that only reads what it captured. Let's write a `count_where` that
takes a predicate, and a function that builds predicates:

*Filename: slow.au*

```aura
def count_where(values: list[int64], keep: def(int64) -> bool) -> int64:
    mut total = 0
    for value in values:
        if keep(value):
            total += 1
    return total

def slower_than(limit: int64) -> def(int64) -> bool:
    return lambda ms: ms > limit

def main():
    durations = [12, 1840, 35, 410, 7]
    over_a_second = slower_than(1000)
    print(count_where(durations, over_a_second))
    print(count_where(durations, slower_than(30)))
    print(count_where(durations, lambda ms: ms < 10))
    print(durations.filter(over_a_second))
```

<span class="caption">Listing 13-5: Returning and passing closures as `def` values</span>

```console
$ aura run slow.au
1
3
1
[1840]
```

`slower_than` is a function that builds functions, and each one it returns
remembers its own limit. When the lambda becomes a `def(int64) -> bool` value,
its environment, holding its copy of `limit`, comes along. A `def` value is a
copy value: copying one shares the same environment, which Aura frees when the
last copy goes away. Nothing can change that environment after the closure is
made, so sharing it is safe, even across tasks.

That rule has three consequences, and the compiler explains each one when it
applies:

- A closure that changes a capture, like `record` above, is not a `def` value.
  Its type is `Callable[mut def(...) -> R]`.
- A closure that gives a capture away on its first call has the type
  `Callable[own def(...) -> R]`.
- A closure can't capture a shared mutable value such as a `Queue` or a
  `sync.Mutex` and still be a `def` value. A shared environment that held a
  handle back to itself could never be freed, so Aura rules the handle out.

Closures in `def` values go anywhere a value goes. Here they are in a field
and in a list:

```aura
type Check = def(int64) -> bool

class Rule:
    name: str
    matches: Check

def main():
    limit = 100
    rules = [
        Rule(name="slow", matches=lambda ms: ms > limit),
        Rule(name="instant", matches=lambda ms: ms == 0),
    ]
    for rule in rules:
        print(f"{rule.name}: {rule.matches(1840)}")

    checks: list[Check] = [lambda ms: ms > limit, lambda ms: ms % 2 == 0]
    print(checks.len())
```

<span class="caption">Listing 13-6: Closures stored in a field and in a list</span>

```console
$ aura run slow.au
slow: true
instant: false
2
```

`slower_than` captures its parameter `limit`. An `int64` is a copy value, so
the lambda takes its own copy when it is created. A parameter that is not a
copy value is different:

```aura check-fail:AU3002
type Check = def(str) -> bool

def named(wanted: str) -> Check:
    return lambda service: service == wanted

def main():
    is_api = named("api")
    print(is_api("api"))
```

```console
$ aura check slow.au
error[AU3002]: lambda cannot capture shared parameter `wanted` by value
 --> slow.au:4:39
  |
4 |     return lambda service: service == wanted
  |                                       ^
  = related slow.au:3:11: shared parameter `wanted` is declared here
  = help: clone `wanted` into an owned local before creating the lambda, or declare the enclosing parameter as `own str`
```

A bare parameter is shared access to a value the caller still owns. A lambda
without a capture list takes its captures by value, and it cannot take a
string the caller still owns. Taking the parameter as `own str` makes `named`
the owner of its argument, and then the lambda is free to keep it.

## Closures over records

Closures are at their most useful with collections of class values. Here is a
list of requests, queried three ways:

*Filename: slow.au*

```aura check-fail:AU3002
class Request:
    service: str
    ms: int64

def main():
    requests = [
        Request(service="api", ms=12),
        Request(service="db", ms=1840),
        Request(service="api", ms=410),
    ]
    slowest = sorted(requests, key=lambda request: request.ms, reverse=true)
    print(slowest.map(lambda request: request.service))
```

```console
$ aura check slow.au
error[AU3002]: cannot move non-copy field `service` out of borrowed value `request`
 --> slow.au:12:47
   |
12 |     print(slowest.map(lambda request: request.service))
   |                                               ^
  = related slow.au:12:30: `request` is borrowed here
  = help: take `request` as `own Request` when the field should be moved, or call `.clone()` on the field to return an independent value
  = fix: replace slow.au:12:54-12:54 with `.clone()`
```

`map` passes each element to the callback with shared access, because the list
still owns its elements after `map` is done. Returning `request.service` would
move the string out of an element the list still owns. The key lambda,
`request.ms`, is fine, since an `int64` copies. This is the same rule we met
with `Summary.add` in the last chapter, and the same fix applies:

```aura
class Request:
    service: str
    ms: int64

def main():
    requests = [
        Request(service="api", ms=12),
        Request(service="db", ms=1840),
        Request(service="api", ms=410),
    ]
    wanted = "api"
    from_api = requests.filter(lambda request: request.service == wanted)
    print(from_api.len())
    slowest = sorted(requests, key=lambda request: request.ms, reverse=true)
    print(slowest.map(lambda request: request.service.clone()))
    print(sum([request.ms for request in requests]))
```

<span class="caption">Listing 13-7: Filtering, sorting, and mapping a list of class values</span>

```console
$ aura run slow.au
2
[db, api, api]
2262
```

`filter` and `map` are eager: each returns a new list right away and leaves
the original in place. `filter` gives back copies of the elements it keeps, so
the list `requests` is still whole for the `sorted` and `sum` that follow.

The total is a comprehension rather than a `map`. Both build the same list,
but `aura verify` reads a comprehension with one `for` element by element,
so it can prove that adding up the three durations doesn't overflow. It
doesn't follow the elements of a list built by `map` into `sum`, and would
report the addition as a check it can't model.

## Function values and proofs

Earlier we called a function type's parameters, modes, and result its
contract. [Chapter 11](/book/ch11-04-contracts-and-proofs) used the same
word for `requires` and `ensures` clauses, and the two meet here: a function
type can carry those clauses too, so that `aura verify` can prove code that
calls a function it has never seen.

Suppose we want one total over the durations in different units. The unit
conversion is a function value, and the total is only safe if that function
never makes a duration larger. We say so on a type alias, by ending it with
`:` and a block of clauses over the callable's named parameters and `result`:

*Filename: scale.au*

```aura
type Scale = def(ms: int64) -> int64:
    requires 0 <= ms and ms <= 86_400_000
    ensures 0 <= result and result <= ms

def to_seconds(ms: int64) -> int64:
    requires ms >= 0
    ensures 0 <= result and result == ms // 1000
    return ms // 1000

def doubled(ms: int64) -> int64:
    requires 0 <= ms and ms <= 86_400_000
    ensures result == ms * 2
    return ms * 2

def total_scaled(durations: list[int64], scale: Scale) -> int64:
    requires len(durations) <= 10_000
    requires forall(ms in durations, 0 <= ms and ms <= 86_400_000)
    ensures result >= 0
    mut total = 0
    for i in range(len(durations)):
        invariant 0 <= total and total <= i * 86_400_000
        total += scale(durations[i])
    return total

def main():
    durations = [12_000, 1_840_000, 35_000]
    print(total_scaled(durations, to_seconds))
```

<span class="caption">Listing 13-8: A callable alias with a contract, and a function that is proved to fit it</span>

```console
$ aura verify scale.au
verified scale.au: 19 of 19 checks proved in 4 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
$ aura run scale.au
1887
```

Two separate proofs happen here. Inside `total_scaled`, the call
`scale(durations[i])` is treated like a call to any function with a
contract. The verifier proves `Scale`'s `requires`, which holds because
every duration is at most a day of milliseconds, and then assumes its
`ensures`, which bounds the result and keeps the invariant. It never needs
to know which function `scale` is.

At the call in `main`, the verifier proves that `to_seconds` fits `Scale`:
every argument `Scale` allows meets `to_seconds`'s own `requires`, and what
`to_seconds` promises implies what `Scale` promises. A function that doesn't
fit is reported where it's passed. Add
`print(total_scaled(durations, doubled))` to `main`:

```console
$ aura verify scale.au
error[AU5101]: cannot prove `doubled` keeps the `ensures` of `Scale`
 --> scale.au:28:5
   |
28 |     print(total_scaled(durations, doubled))
   |     ^
  = note: in `main` (ensures check)
verified scale.au: 22 of 23 checks proved in 4 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

A callable contract exists for the verifier. The running program doesn't
check it: with `--no-verify`, `aura run` accepts `doubled` and prints a
total, and each function still checks its own `requires` and `ensures` when
it's called. Without the flag, `aura run` stops before running anything, for
the same reason `aura verify` gave, because the unproved clause is one we
wrote. The alias
names every parameter and takes none as `mut`. The
[Manual](/manual/contracts#callable-contracts) shows the same contract on a
class field and on a function's result.

Closures that leave the function that made them are where the verifier's
knowledge runs out today, and the reason is the capture. Take a function
that builds a converter for a unit:

```aura verify-fail:AU5101
def per_unit(unit: int64) -> def(int64) -> int64:
    return lambda ms: ms // unit

def main():
    durations = [12_000, 1_840_000, 35_000]
    to_seconds = per_unit(1000)
    print(durations.map(to_seconds))
```

```console
$ aura verify unit.au
error[AU5101]: cannot prove integer result in range
 --> unit.au:2:23
  |
2 |     return lambda ms: ms // unit
  |                       ^
  = note: in `per_unit::__lambda_2_12` (overflow check)
  = note: counterexample: unit = -1, ms = -9223372036854775808
error[AU5101]: cannot prove divisor is not zero
 --> unit.au:2:23
  |
2 |     return lambda ms: ms // unit
  |                       ^
  = note: in `per_unit::__lambda_2_12` (division by zero check)
  = note: counterexample: unit = 0, ms = 0
verified unit.au: 1 of 3 checks proved in 3 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

We can see that `per_unit` is called with 1000. But the lambda outlives the
call that made it, so the verifier checks its body as a function of its own,
and in that function a captured value is a parameter it knows nothing about.
It reports that `unit` could be 0, and a caller learns nothing about what the
closure returns. A lambda passed where a `Scale` is expected is checked
against `Scale` the same way, without knowing its captures. A lambda that
is called where it's made fares better: the verifier follows it into its
body with the values it captured, which is why the `filter` and `map`
lambdas earlier in this section raised no complaints. A local `def` can
also state its own `requires` and `ensures`, and is then called through
them; the [Manual](/manual/contracts#local-functions) shows how.

None of this changes how the program runs: the division is still checked
at run time. In a `strict` package `aura run` refuses the program, and since
the unproved checks are implicit ones, a package at the `contracts` level
runs it. When a callback's
arithmetic matters enough to prove and the callback travels, make it a
named function with a contract, as `to_seconds` is.

## Choosing between a lambda and a named function

A lambda earns its place when the behavior is short and only makes sense next
to the call that uses it, as a sort key or a filter condition usually does.
When the logic needs a statement, a name, or a test of its own, a named
function is clearer, and you can still give it captured values by passing them
as arguments from a small lambda. The [Manual](/manual/closures) has the full
rules, including how closures cross into tasks, which [Chapter 15](/book/ch15-00-concurrency)
takes up.

The pattern from Listing 13-5, a function that takes some configuration and
returns a closure built from it, is more general than it looks. If the
configuration is itself a function, the result is a wrapped version of that
function. That is a decorator, and it is where we go next.
