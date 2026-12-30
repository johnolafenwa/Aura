# Contracts and proofs

A test checks the inputs you thought of. When `test_discount` passes, we know
`apply_discount` works for the carts in that test, and we hope it works for
the rest. Most of the time that hope is well founded. But the bugs that reach
production tend to live in exactly the inputs nobody wrote down: a percentage
above 100, a price near the top of `int64`, an empty list.

Aura lets a function state what it needs and what it promises, as part of
its signature, and then `aura verify` can prove that those statements hold
for every input, not only the ones in your tests. In this section we'll add
contracts to the discount function from `checkout`, watch the verifier find
inputs that break it, and fix it until every check is proved.

## Stating what a function needs

Here is `apply_discount` with two new kinds of line at the top of its body:

*Filename: src/main.au*

```aura verify-fail:AU5101
def apply_discount(cents: int64, percent: int64) -> int64:
    requires 0 <= percent and percent <= 100
    ensures 0 <= result and result <= cents
    return cents - cents * percent // 100

def main():
    print(apply_discount(2500, 10))
    print(apply_discount(2500, 150))
```

<span class="caption">Listing 11-8: A discount with a `requires` and an `ensures` clause</span>

A `requires` clause is a condition the caller must meet: a percentage from 0
to 100. An `ensures` clause is a promise the function makes about its
`result`: the discounted price is never negative and never more than the
original. Both are ordinary `bool` expressions, and Aura checks them twice.
Before the program starts, `aura run` asks the verifier to prove them, which
we'll come to in a moment. While the program runs, each clause is checked
again at every call. To watch the run-time check on its own, we can skip the
proof for one command with `--no-verify`, and then the second call stops the
program at once:

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
2250
error[AU4009]: `requires` clause failed: `0 <= percent and percent <= 100`
 --> src/main.au:2:14
  |
2 |     requires 0 <= percent and percent <= 100
  |              ^
  = note: Aura call chain (innermost first): apply_discount at 1:1 -> main at 6:1
```

That's already better than an `assert` buried in the body, because the
condition is where every caller and every reader will look for it. The
[contracts manual page](/manual/contracts) has the full rules for what a
clause may say.

## Proving it

A failed `requires` at run time still needs a run that reaches it. Let's ask
the verifier instead, which is what `aura run` does when we don't tell it
not to. `aura verify` needs an SMT solver, a program that
answers logic questions; install Z3 with `brew install z3`, `apt install z3`,
or `pip install z3-solver`.

```console
$ aura verify src/main.au
error[AU5101]: cannot prove `ensures` clause `0 <= result and result <= cents`
 --> src/main.au:3:13
  |
3 |     ensures 0 <= result and result <= cents
  |             ^
  = note: in `apply_discount` (ensures check)
  = note: counterexample: cents = -1, percent = 1
error[AU5101]: cannot prove integer result in range
 --> src/main.au:4:20
  |
4 |     return cents - cents * percent // 100
  |                    ^
  = note: in `apply_discount` (overflow check)
  = note: counterexample: cents = 9223372036854775807, percent = 100
error[AU5101]: cannot prove `requires` of `apply_discount` holds: `0 <= percent and percent <= 100`
 --> src/main.au:8:5
  |
8 |     print(apply_discount(2500, 150))
  |     ^
  = note: in `main` (requires check)
verified src/main.au: 3 of 6 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Nothing ran. The verifier read every path through both functions and found
three checks that can fail, each with inputs that make it fail. The last one
we expected: `main` passes 150. The other two are real bugs that no test of
ours would have found. A negative price of `-1` cents breaks the promise that
the result is at least 0, and a price near the top of `int64` overflows when
it's multiplied by 100. Neither looks likely, but `cents` comes from a price
file, and a price file can say anything.

Without `--no-verify`, `aura run` stops at the same place. It reports the
broken `ensures` and the call that passes 150, ends with `AU5151`
("verification stopped the build"), and runs nothing. It doesn't stop for
the overflow; we'll see why at the end of this section.

The fix is to say what a price is. Cart prices in `checkout` are never
negative and never more than ten billion dollars, so we require that, and we
fix the call in `main`:

```aura
def apply_discount(cents: int64, percent: int64) -> int64:
    requires 0 <= cents and cents <= 1_000_000_000_000
    requires 0 <= percent and percent <= 100
    ensures 0 <= result and result <= cents
    return cents - cents * percent // 100

def main():
    print(apply_discount(2500, 10))
    print(apply_discount(2500, 100))
```

<span class="caption">Listing 11-9: A discount whose checks are all proved</span>

```console
$ aura verify src/main.au
verified src/main.au: 8 of 8 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Eight checks, all proved: both `requires` at both calls, the `ensures`, and
the arithmetic, which cannot overflow because `cents * percent` is at most a
hundred trillion. That is a statement about every possible input, which is
something no number of tests can make.

Notice how `main` was verified. The verifier didn't look inside
`apply_discount` to see what it does; it only proved the `requires` at each
call and then assumed the `ensures`. Each function is proved on its own, from
the contracts of the functions it calls. That keeps proofs fast, and it means
a contract is the whole agreement between a function and its callers: if a
caller needs to know something about the result, the callee has to promise
it.

We can also bound a floating-point value before converting it to an integer.
Suppose we want to display a sensor reading as a percentage. We ask the
caller for a finite reading and clamp it to the display range.

<<< ../../examples/numbers/float_ranges.au{aura}

We get `0`, `37`, and `100`. The cast drops the fraction from `37.9`.
The verifier checks that the number fits in a byte and that the result
never exceeds 100. Try moving the cast before the clamp. The caller can
pass a finite reading of `300.0`, which won't fit in a byte.

## Loops need invariants

Totals are where overflow likes to hide. Here's a cart total that clamps each
price to a sane range before adding it, walking the list with a `while`
loop and a counter of its own:

```aura verify-fail:AU5101
def cart_total(prices: list[int64]) -> int64:
    requires len(prices) <= 10_000
    mut total = 0
    mut i = 0
    while i < len(prices):
        price = min(max(prices[i], 0), 1_000_000)
        total += price
        i += 1
    return total

def main():
    print(cart_total([1250, 499, 2000]))
```

Every price is at most a million cents and there are at most ten thousand of
them, so the total can't overflow. The verifier disagrees:

```console
$ aura verify src/main.au
error[AU5101]: cannot prove integer result in range
 --> src/main.au:7:9
  |
7 |         total += price
  |         ^
  = note: in `cart_total` (overflow check)
  = note: counterexample: len(prices) = 1
verified src/main.au: 3 of 4 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The verifier proves a loop one iteration at a time, so it doesn't know how
many times `total += price` has already run. It knows only what never changes
in the loop and what the loop says about itself. Our reasoning above used a
fact about `total` that we never wrote down: after `i` iterations it's at
most `i` million. That fact leans on another one, that `i` never passes the
length of the list, which is at most ten thousand. Writing both as
`invariant` lines gives the verifier what it needs:

```aura
def cart_total(prices: list[int64]) -> int64:
    requires len(prices) <= 10_000
    mut total = 0
    mut i = 0
    while i < len(prices):
        invariant 0 <= i and i <= len(prices)
        invariant 0 <= total and total <= i * 1_000_000
        price = min(max(prices[i], 0), 1_000_000)
        total += price
        i += 1
    return total

def main():
    print(cart_total([1250, 499, 2000]))
```

<span class="caption">Listing 11-10: A loop invariant that bounds the running total</span>

```console
$ aura verify src/main.au
verified src/main.au: 7 of 7 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The verifier proves each invariant twice: once on entry, where `i` and
`total` are 0, and once after an arbitrary iteration, assuming it held
before. Then it can use them inside the loop to prove the addition safe.
Invariants are also checked at run time, like every contract, so they
document the loop for the next reader and guard it in every run.

The verifier does work out a few simple loop facts by itself. Write the same
total as `for i in range(len(prices))` and it knows where the counter is,
and it can bound a running total this plain without help, which is one
reason the next section prefers `range` loops. It can't guess in general,
though, and once a loop does something more interesting than adding a
clamped number, the invariant is yours to write.

## Proofs and run-time checks

A proof is also what lets a check go. `aura build` leaves out the bounds,
overflow and contract checks it has proved can never fail. A function's
`requires` always stays, so a value that arrives from outside still meets it
while the program runs, and `aura run` keeps every check. The program may
still compute the condition of a contract whose check is gone, so a `forall`
over a long list keeps its cost.

What the verifier decides is whether the program may run at all. `aura run`,
`aura build`, and `aura test` verify the program first, at a *verification
level* that a package sets in its `Aura.toml`:

```toml
[verify]
level = "strict"
```

This is what `aura new` writes. At `strict`, every check must be proved: the
clauses you wrote, and the implicit checks too, which are each overflow,
division, index, and key check. A `public` function without a contract is an
error as well, because callers in other modules have nothing to be verified
against. That's why `aura run` refuses both Listing 11-8 and the first
`while` version of `cart_total`. `aura verify --strict` checks a program at
this level without building it, and every listing in this book passes it,
apart from the ones like Listing 11-8 that show a proof failing on purpose.

At `contracts`, the command stops only when a check you wrote is not proved:
a `requires` at a call, an `ensures`, an `invariant`, a `decreases`, or an
`assert`. The first `cart_total` would run, because its only open check was
an overflow nobody had written down. That check stays in the program and
stops it if a run ever reaches it. `contracts` is a useful step for code that
isn't ready for `strict` yet. It's also the level for a single file outside a
package, and for a package whose manifest has no `[verify]` section.

Setting `level = "off"` skips the step, and `--no-verify` skips it for one
command, as we did above.

## Every function has a status

`aura verify --report` sums the checks up by function. Each function is
*proved* when all of its checks are, *runtime-checked* when an overflow,
index, or key check is still open, *failed* when a contract clause or an
`assert` is not proved, and *trusted* when you said so in the source.

Two markers above a `def` change what a function promises. `@verified`
says every check must be proved, the implicit ones too, so a single open
check is an error; it asks for `strict` on one function, whatever the
package's level. `@trusted("reason")` says the body is not proved, and
why: callers are still verified against its contract, and the contract stays
a run-time check. And while you write the contract first, the body can be a
`todo` line, which callers are verified against at once:

```aura verify-fail:AU5150
@verified
def cart_total(prices: list[int64]) -> int64:
    requires len(prices) <= 1000
    requires forall(price in prices, 0 <= price and price <= 100000)
    ensures result >= 0
    todo

def main():
    print("total later")
```

A run that reaches the `todo` stops, and `aura verify` reports it until the
body is written. Because the function is `@verified`, it stays failed until
every check of the finished body is proved.

So far the contracts have been about single integers, and the one loop we
proved clamps every price because it knows nothing about the list it was
given. Real carts are lists and dictionaries, and real loops search and
build things. In the next section we'll say what is true of every element
of a list, prove what a loop builds, and prove that a loop ends.
