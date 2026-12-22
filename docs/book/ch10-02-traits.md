# Traits

A trait names a set of methods that a type can promise to provide. Code that
works with "any type that has these methods" asks for the trait, and the
compiler checks the promise on both sides: that each type claiming the trait
really has the methods, and that generic code only calls methods the trait
provides. If you've used Python's abstract base classes, Go's interfaces, or
Rust's traits, the idea will be familiar. The Aura version is closest to
Rust's.

We'll leave `largest` broken for a moment and build up traits with a different
example: a small shop that sells books and coffee. Different items are priced
in different ways, but the till only needs to know a name and a price.

## Declaring and implementing a trait

Here's a trait for things with a price, and two classes that implement it:

*Filename: src/main.au*

```aura verify-fail:AU5101
trait Priced:
    def name(self) -> str
    def price_cents(self) -> int64

    def label(self) -> str:
        return f"{self.name()}: {self.price_cents()} cents"

class Book:
    title: str
    pages: int64

class Coffee:
    size: str
    shots: int64

impl Priced for Book:
    def name(self) -> str:
        return self.title.clone()

    def price_cents(self) -> int64:
        return 500 + self.pages * 2

impl Priced for Coffee:
    def name(self) -> str:
        return f"{self.size} coffee"

    def price_cents(self) -> int64:
        return 300 + self.shots * 75

    def label(self) -> str:
        return f"{self.name()} ({self.shots} shots): {self.price_cents()} cents"

def main():
    novel = Book(title="Emma", pages=400)
    latte = Coffee(size="large", shots=2)
    print(novel.price_cents())
    print(novel.label())
    print(latte.label())
```

<span class="caption">Listing 10-6: A `Priced` trait with two required methods and one default method</span>

The prices here are multiplied out of numbers that nothing limits, so the
verifier can't prove they fit. To keep the listings about traits, we'll run
them with `--no-verify`:

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
1300
Emma: 1300 cents
large coffee (2 shots): 450 cents
```

The `trait` block lists method signatures. `name` and `price_cents` end at the
signature, with no body: they're *required*, and every implementation must
supply them. `label` has a body, which makes it a *default* method. An
implementation gets it for free and may replace it. A default method can call
the trait's other methods, as `label` does, because every type that implements
`Priced` is guaranteed to have them.

An `impl Priced for Book:` block is where `Book` keeps its promise. `Book` uses
the default `label`. `Coffee` overrides it to show the number of shots. Once
the implementation exists, the trait's methods are called like any other
method: `novel.label()`.

`Book.name` returns `self.title.clone()`. The method has shared access to
`self`, so it can't hand out the title it doesn't own; `clone` makes an
independent owned `str` to return.

The program runs, but `aura verify` doesn't accept it yet: it reports the
arithmetic in both `price_cents` methods as unproved. That's a real gap in
the code, not a quirk of the tool, and we'll see what it is and fix it in
[Contracts on trait methods](#contracts-on-trait-methods) below. Until then,
the listings in this section share it.

The compiler holds implementations to the trait's contract. Leave out a
required method and the `impl` block is rejected where it starts:

```aura check-fail:AU2999
trait Priced:
    def price_cents(self) -> int64
    def name(self) -> str

class Sticker:
    design: str

impl Priced for Sticker:
    def price_cents(self) -> int64:
        return 99
```

```console
$ aura check src/main.au
error[AU2999]: impl of `Priced` for `Sticker` is missing method `name`
 --> src/main.au:8:1
  |
8 | impl Priced for Sticker:
  | ^
```

Changing a signature is rejected too, even a change that looks harmless, like
returning `int32` where the trait says `int64`:

```aura check-fail:AU2999
trait Priced:
    def price_cents(self) -> int64

class Sticker:
    design: str

impl Priced for Sticker:
    def price_cents(self) -> int32:
        return 99
```

```console
$ aura check src/main.au
error[AU2999]: method `price_cents` in impl of `Priced` does not match the trait signature
 --> src/main.au:8:5
  |
8 |     def price_cents(self) -> int32:
  |     ^
```

The receiver, the parameter types and their ownership modes, and the return
type all have to match. That strictness is what lets generic code rely on a
trait without seeing the implementations.

## Trait bounds

Now for the payoff. A generic function can require that its type parameter
implements a trait by writing a *bound* after the parameter: `T: Priced`.
Inside the function, any method of `Priced` can be called on a `T`:

```aura verify-fail:AU5101
trait Priced:
    def name(self) -> str
    def price_cents(self) -> int64

    def label(self) -> str:
        return f"{self.name()}: {self.price_cents()} cents"

class Book:
    title: str
    pages: int64

class Coffee:
    size: str
    shots: int64

impl Priced for Book:
    def name(self) -> str:
        return self.title.clone()

    def price_cents(self) -> int64:
        return 500 + self.pages * 2

impl Priced for Coffee:
    def name(self) -> str:
        return f"{self.size} coffee"

    def price_cents(self) -> int64:
        return 300 + self.shots * 75

    def label(self) -> str:
        return f"{self.name()} ({self.shots} shots): {self.price_cents()} cents"

def total_cents[T: Priced](items: list[T]) -> int64:
    mut total = 0
    for item in items:
        total += item.price_cents()
    return total

def print_receipt[T: Priced](items: list[T]):
    for item in items:
        print(item.label())
    print(f"total: {total_cents(items)} cents")

def main():
    books = [Book(title="Dune", pages=600), Book(title="Emma", pages=400)]
    print_receipt(books)
    order: list[Book | Coffee] = [Book(title="Dune", pages=600), Coffee(size="large", shots=2)]
    print_receipt(order)
```

<span class="caption">Listing 10-7: Generic functions bounded by `Priced`</span>

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
Dune: 1700 cents
Emma: 1300 cents
total: 3000 cents
Dune: 1700 cents
large coffee (2 shots): 450 cents
total: 2150 cents
```

The bound works in both directions. Inside `total_cents`, it's what allows
`item.price_cents()`. Without it, the compiler has no reason to think a `T` has
that method:

```aura check-fail:AU2999
def total_cents[T](items: list[T]) -> int64:
    mut total = 0
    for item in items:
        total += item.price_cents()
    return total
```

```console
$ aura check src/main.au
error[AU2999]: unsupported method call `price_cents` on `T`
 --> src/main.au:4:23
  |
4 |         total += item.price_cents()
  |                       ^
```

At the call site, the bound is a requirement the argument must meet.
`print_receipt(books)` is fine because `Book` implements `Priced`.

The second call is more interesting. `order` is a list of `Book | Coffee`, a
union of two types. A union satisfies a bound when every member implements the
trait with the same method signatures, so `print_receipt` accepts it, and each
`item.label()` call runs the implementation for whichever type that element
actually is. That's one way to put different kinds of items in one list: the
union names the exact set of types, and the compiler checks every one of them.

When the set of types is open, so that code written later can add its own,
name the trait instead. `dyn Priced` is the type of a value of any type that
implements `Priced`, so a `list[dyn Priced]` holds books, coffees, and
whatever else implements the trait. A value converts where it is stored, and
each `item.label()` call still runs the implementation for the type that
element actually is. A trait object gives up what the compiler can no longer
know: it has no `==` and no `clone()`, and you reach only the methods the
trait declares. Where nothing names the type, say it yourself with `as`:
`[book as dyn Priced, coffee]` is a `list[dyn Priced]`. When you do need the
type back, `match` asks for it by name: `case Book as book:` runs when the
item is a book, and a final `case _:` takes everything else. To hand a trait
object to a task, declare the trait with `Transfer` as a supertrait, as
[Chapter 15](/book/ch15-01-tasks-and-task-groups) explains. We'll come
back to trait objects in [their own section](/book/ch10-05-trait-objects) at
the end of this chapter.

### Traits are nominal

Here's a mistake that comes naturally to a Python programmer. A `Sticker` class
has a `price_cents` method with exactly the right signature, but nobody wrote
`impl Priced for Sticker`:

```aura check-fail:AU2002
trait Priced:
    def price_cents(self) -> int64

class Sticker:
    design: str

    def price_cents(self) -> int64:
        return 99

def total_cents[T: Priced](items: list[T]) -> int64:
    mut total = 0
    for item in items:
        total += item.price_cents()
    return total

def main():
    print(total_cents([Sticker(design="cat")]))
```

```console
$ aura check src/main.au
error[AU2002]: type `Sticker` does not implement trait `Priced`
 --> src/main.au:17:11
   |
17 |     print(total_cents([Sticker(design="cat")]))
   |           ^
```

In Python's duck typing, having the method would be enough. In Aura a type
implements a trait only through an `impl` block, never because its method names
happen to line up. A method called `price_cents` on a sticker might mean
something unrelated to the till's idea of a price, and `impl Priced for
Sticker` is where someone states that it means the same thing. It's one line of
ceremony in exchange for never being surprised by an accidental match.

### Several bounds, and traits that build on traits

A type parameter can have more than one bound, joined with `+`, as in `T:
Priced + Display`. The function can then call the methods of every trait in the
list, and the argument must implement all of them. We'll use that form shortly.

A trait can also require another trait. If every priced thing needs a name, we
can split `name` into its own trait and make `Priced` depend on it:

```aura verify-fail:AU5101
trait Named:
    def name(self) -> str

trait Priced: Named:
    def price_cents(self) -> int64

    def label(self) -> str:
        return f"{self.name()}: {self.price_cents()} cents"

class Book:
    title: str
    pages: int64

impl Priced for Book:
    def price_cents(self) -> int64:
        return 500 + self.pages * 2

impl Named for Book:
    def name(self) -> str:
        return self.title.clone()

def show[T: Priced](item: T):
    print(item.name())
    print(item.label())

def main():
    show(Book(title="Emma", pages=400))
```

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
Emma
Emma: 1300 cents
```

`trait Priced: Named:` reads "`Priced` requires `Named`". The second colon ends
the header. `Named` is a *supertrait* of `Priced`, so the default `label` can
call `self.name()`, and a bound of `T: Priced` gives `show` access to `name` as
well. Implementing `Priced` doesn't implement `Named` for you, though. If we
delete the `impl Named for Book` block, the compiler reports `impl of `Priced`
for `Book` requires supertrait `Named``.

### Using a field's implementation

Suppose a car gets its displayed name from its engine. If both types should satisfy `Named`, a forwarding declaration lets us write the naming logic once.

<<< ../../examples/traits/delegation.au{aura}

The last line prints `electric`. A function taking a `T: Named` can call `name()` on the car without knowing which field supplies it. If the car needs its own spelling later, we can add a colon and implement `name` in the delegation suite.

## Contracts on trait methods

A signature says what a method takes and returns. It can't say that a price
is never negative, and `total_cents` quietly depends on that: a negative
price would take money off the receipt, and a huge one would overflow the
total. A trait method can state such a promise as a *contract*, and
`aura verify`, the prover that [section
11.4](/book/ch11-04-contracts-and-proofs) introduces in full, holds every
implementation to it. Let's give `price_cents` an `ensures` clause, a promise
about its `result`, and see how `Book` does:

*Filename: src/main.au*

```aura verify-fail:AU5101
trait Priced:
    def price_cents(self) -> int64:
        ensures 0 <= result and result <= 1_000_000

class Book:
    title: str
    pages: int64

impl Priced for Book:
    def price_cents(self) -> int64:
        return 500 + self.pages * 2

def main():
    novel = Book(title="Emma", pages=400)
    print(novel.price_cents())
```

A trait method with a contract ends its signature with a colon and lists its
clauses underneath. It's still a required method, because clauses aren't a
body. The program runs and prints `1300`. The verifier is harder to
satisfy:

```console
$ aura verify src/main.au
error[AU5101]: cannot prove `ensures` clause `0 <= result and result <= 1_000_000`
 --> src/main.au:3:17
  |
3 |         ensures 0 <= result and result <= 1_000_000
  |                 ^
  = note: in `Priced for Book.price_cents` (ensures check)
  = note: counterexample: self.title = "", self.pages = 4611686018427387904
error[AU5101]: cannot prove integer result in range
 --> src/main.au:11:16
   |
11 |         return 500 + self.pages * 2
   |                ^
  = note: in `Priced for Book.price_cents` (overflow check)
  = note: counterexample: self.title = "", self.pages = 4611686018427387904
error[AU5101]: cannot prove integer result in range
 --> src/main.au:11:27
   |
11 |         return 500 + self.pages * 2
   |                           ^
  = note: in `Priced for Book.price_cents` (overflow check)
  = note: counterexample: self.title = "", self.pages = 4611686018427387904
verified src/main.au: 0 of 3 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Our novel has 400 pages, but the contract is about every `Book` that can
exist, and nothing stops one from having four quintillion pages, or a
negative number of them. For such a book the multiplication overflows, the
addition overflows, and the price lands outside the promised range. Each
error comes with a *counterexample*, a value of `self` that breaks the check.
The first note also shows where the clause was checked: in `Priced for
Book.price_cents`. The trait wrote the promise once, and each `impl` inherits
it and has to prove it.

The fix is to make the method keep the promise for any page count, by
clamping the count before using it. With that done for both types, the till
can rely on the contract:

*Filename: src/main.au*

```aura
trait Priced:
    def price_cents(self) -> int64:
        ensures 0 <= result and result <= 1_000_000

class Book:
    title: str
    pages: int64

class Coffee:
    size: str
    shots: int64

impl Priced for Book:
    def price_cents(self) -> int64:
        return 500 + min(max(self.pages, 0), 5_000) * 2

impl Priced for Coffee:
    def price_cents(self) -> int64:
        return 300 + min(max(self.shots, 0), 10) * 75

def total_cents[T: Priced](items: list[T]) -> int64:
    requires len(items) <= 10_000
    ensures result >= 0
    mut total = 0
    for position, item in enumerate(items):
        invariant 0 <= total
        invariant total <= position * 1_000_000
        total += item.price_cents()
    return total

def main():
    books = [Book(title="Dune", pages=600), Book(title="Emma", pages=400)]
    print(total_cents(books))
    coffees = [Coffee(size="large", shots=2)]
    print(total_cents(coffees))
```

<span class="caption">Listing 10-8: A trait contract that both implementations keep and a generic function relies on</span>

```console
$ aura run src/main.au
3000
450
$ aura verify src/main.au
verified src/main.au: 13 of 13 checks proved in 6 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Look at `total_cents`. It's generic, so when the verifier reads
`item.price_cents()` it has no idea which implementation will run, and it
doesn't need one. The call relies on the trait's contract: whatever `T` is,
the price is between 0 and a million cents. With that, and a `requires`
clause that caps the receipt at ten thousand items, the two `invariant` lines
state what is true at the start of every pass through the loop: the total
isn't negative, and it's at most a million cents for each item already
added. That bounds the total at ten billion cents, far inside an `int64`, so
the addition is proved never to overflow.

This is the same bargain a trait bound makes with the type checker, carried
over to values. A bound lets generic code call a method without seeing the
implementations. A contract lets generic code reason about what the method
returns without seeing them either, and a type added next year has to prove
the same promise before a receipt can include it. An implementation may add
`ensures` clauses of its own, and callers that know the exact type can use
them. The [contracts manual page](/manual/contracts#trait-methods) has the
rules for refining a trait's contract.

There is one gap today. A call on a union such as `Book | Coffee` doesn't
pick up the trait's contract in the verifier, so passing the `order` list
from Listing 10-7 to this `total_cents` leaves the loop's checks unproved.
Calls through a type parameter and through `dyn Priced` do rely on it.

## Traits the language knows about

A few traits have names the compiler recognizes, and implementing them changes
how your type behaves with the language's own syntax.

### `Display`: how a value prints

Prices in cents are awkward to read. Let's give them a type of their own:

```aura
copy class Money:
    cents: int64

impl Display for Money:
    def display(self) -> str:
        return f"${self.cents // 100}.{self.cents % 100:02}"

def main():
    price = Money(cents=1250)
    print(price)
    print(f"due today: {price}")
    print([price, Money(cents=5)])
    print(str(price).len())
```

```console
$ aura run src/main.au
$12.50
due today: $12.50
[$12.50, $0.05]
6
```

`Display` is part of every module's prelude, so we can implement it without
declaring it. Its one method, `display`, returns the text for the value.
`print`, `str()`, and f-strings all use it, and so does printing a `Money`
inside a list, which is why the third line shows `$12.50` instead of
`Money(cents=1250)`. A type without a `Display` implementation keeps the
structural rendering you've seen all along.

`Money` is a `copy class`, which makes its values copy values like integers. It
holds a single integer, so copying it is as cheap as copying the integer, and
we're about to pass prices around freely.

You can implement `Display` only for a class or enum declared in the same
module, and only once per type. One type gets one rendering, decided by the
module that owns it.

### Operators

Adding two `Money` values seems natural, but the compiler doesn't know what `+` means for them:

```aura check-fail:AU2999
copy class Money:
    cents: int64

def main():
    print(Money(cents=1300) + Money(cents=450))
```

```console
$ aura check src/main.au
error[AU2999]: unsupported operands for binary expression: `Money`
 --> src/main.au:5:11
  |
5 |     print(Money(cents=1300) + Money(cents=450))
  |           ^
```

When no builtin rule applies, Aura turns `a + b` into a call to the `add`
method of a trait named `Add`. Like `Display`, `Add` is in the prelude, so we
only have to implement it:

```aura verify-fail:AU5101
copy class Money:
    cents: int64

impl Display for Money:
    def display(self) -> str:
        return f"${self.cents // 100}.{self.cents % 100:02}"

impl Add[Money, Money] for Money:
    def add(self, rhs: Money) -> Money:
        return Money(cents=self.cents + rhs.cents)

def main():
    book = Money(cents=1300)
    coffee = Money(cents=450)
    print(book + coffee)
    mut total = Money(cents=0)
    for price in [book, coffee, coffee]:
        total += price
    print(total)
```

<span class="caption">Listing 10-9: Implementing `Add` gives `Money` a `+` operator</span>

```console
$ aura run --no-verify src/main.au
warning[AU5153]: verification skipped: `--no-verify` was given
$17.50
$22.00
```

`Add` is a generic trait with two parameters: the type on the right of the `+`
and the type of the result. `impl Add[Money, Money] for Money` says "a `Money`
plus a `Money` is a `Money`". Once that exists, `book + coffee` calls our
`add`, and `total += price` works too.

`aura verify` reports one open check here, the `+` inside `add`. Two
arbitrary amounts can add up to more than an `int64` holds, and the usual
fix, a `requires` that bounds the sum, isn't available: an implementation
can't demand more of its callers than the trait method does, and the
prelude's `Add` promises nothing about its operands. Nor can an `impl`
method be marked `@trusted` yet. So this listing stays unproved for now, and
in a `strict` package it needs `--no-verify` or a lower level. The addition is still checked when it runs, and a sum that overflows traps with
`AU4002` rather than wrapping around to a negative amount.

The other operators follow the same pattern: `Sub`, `Mul`, `Div`, `FloorDiv`,
and `Mod` for `-`, `*`, `/`, `//`, and `%`, `Neg` and `Not` for unary `-` and
`not`, and `Ord` for the comparisons `<`, `<=`, `>`, and `>=`. Only `Add`
and `Ord` are in the prelude; a module that wants one of the others declares
it, with the shape the [Manual](/manual/generics-and-traits) lists. Two
things stay fixed: `==` and `!=` always use Aura's builtin structural equality,
and `and` and `or` can't be overloaded.

### Letting the compiler write it

Many orderings and renderings just follow the fields. For those, write the
`impl` line with no body, and the compiler writes the methods:

```aura
class Release:
    major: int64
    minor: int64
    name: str

impl Ord for Release
impl Display for Release
impl Eq for Release
impl Hash for Release

@trusted("the verifier does not model sorting by a derived order yet")
def main():
    mut releases = [
        Release(major=2, minor=0, name="cedar"),
        Release(major=1, minor=4, name="birch"),
        Release(major=1, minor=10, name="aspen"),
    ]
    releases.sort()
    print(releases)
    print(releases[0] < releases[1])
    print(releases[0].hash() == Release(major=1, minor=4, name="birch").hash())
```

```console
$ aura run src/main.au
[Release(major=1, minor=4, name=birch), Release(major=1, minor=10, name=aspen), Release(major=2, minor=0, name=cedar)]
true
true
```

The derived `Ord` compares `major`, then `minor`, then `name`, and the first
field that differs decides, so `1.10` sorts after `1.4`, as a version
should. The `@trusted` line is there because the verifier can't yet
follow a sort that uses a derived order, so it can't prove that
`releases[1]` exists after the sort. The sort and the indexes are still
checked when the program runs. The derived `Display` prints the fields in the order we declared
them. `Eq` and `Hash` are prelude traits too: `eq` is the same `==` we've
used all along, and `hash` gives a `uint64` that is equal for equal values.
A field whose type has no order, such as a `dict`, makes the derived `Ord`
an error that names the field. The
[Manual](/manual/generics-and-traits#derived-implementations) lists the
field types each derive accepts.

## Fixing `largest`

We now have everything `largest` needs. Its body uses `>`, and `>` on a type
parameter is a call to `Ord.gt`. So the bound we want is `T: Ord[T]`: "a `T`
can be compared with another `T`". `Ord` is in the prelude too, and the
prelude implements it for the numeric types and `str`. While we're at it,
we'll give `largest` an empty-list answer of `None` instead of trapping on
`pop`, and implement `Ord` for `Money`:

*Filename: src/main.au*

```aura
copy class Money:
    cents: int64

impl Display for Money:
    def display(self) -> str:
        return f"${self.cents // 100}.{self.cents % 100:02}"

impl Ord[Money] for Money:
    def lt(self, rhs: Money) -> bool:
        return self.cents < rhs.cents

    def le(self, rhs: Money) -> bool:
        return self.cents <= rhs.cents

    def gt(self, rhs: Money) -> bool:
        return self.cents > rhs.cents

    def ge(self, rhs: Money) -> bool:
        return self.cents >= rhs.cents

def largest[T: Ord[T]](values: own list[T]) -> T | None:
    mut rest = values
    if rest.len() == 0:
        return None
    mut best = rest.pop()
    while rest.len() > 0:
        candidate = rest.pop()
        if candidate > best:
            best = candidate
    return best

def announce[T: Ord[T] + Display](values: own list[T]):
    winner = largest(values)
    if winner is None:
        print("nothing to compare")
    else:
        print(f"largest: {winner}")

def main():
    print(largest([3, 9, 4]))
    print(largest(["pear", "fig", "plum"]))
    announce([Money(cents=1300), Money(cents=450), Money(cents=1700)])
    empty: list[Money] = []
    announce(empty)
```

<span class="caption">Listing 10-10: A generic `largest` bounded by `Ord`, used with integers, strings, and `Money`</span>

```console
$ aura run src/main.au
9
plum
largest: $17.00
nothing to compare
```

One function now serves all three types, and the signature says exactly what
it needs. Inside `impl Ord[Money] for Money`, `self.cents < rhs.cents`
compares two integers with the builtin rule, so there's no recursion. Builtin
rules always take precedence over trait dispatch.

`announce` shows the `+` form of bounds: it calls `largest`, which needs
`Ord[T]`, and prints the winner, which needs `Display`. Its bound states both.
The `Display` bound is a real requirement, not a formality. `announce([3, 9,
4])` is rejected with `type `int64` does not implement trait `Display``,
because integers print through a builtin rule rather than through a `Display`
implementation.

If a module declares its own trait named `Ord`, `Add`, or `From`, that
declaration wins inside the module and the prelude's is out of the picture
there. That keeps older code that declared these traits itself working, but
the builtin types then have no implementations of your version until you
write them.

## Limits worth knowing

Traits on builtin types come with one rule. A trait method can't have the same
name as a builtin method of the type it's implemented for, because the builtin
would always win and your method would never run. The compiler rejects the
collision up front:

```aura check-fail:AU2006
trait Sized:
    def len(self) -> int64

impl Sized for str:
    def len(self) -> int64:
        return 0
```

```console
$ aura check src/main.au
error[AU2006]: trait method `len` collides with builtin method `str.len`
 --> src/main.au:5:5
  |
5 |     def len(self) -> int64:
  |     ^
  = help: rename the trait method; builtin methods cannot be shadowed by trait implementations
```

A few features you may know from other languages don't exist in Aura today:
associated constants and `where` clauses. A trait call is resolved at compile
time to one implementation, except on a union or a `dyn Trait` value, where it
runs the implementation for the type the value holds. When you need a list of
mixed types, use a union for a fixed set, as Listing 10-7 did, or
`list[dyn Trait]` for an open one. The
[Manual](/manual/generics-and-traits#trait-objects) has the complete rules for
trait objects, implementations, overlap, and dispatch.

There's one more kind of trait method we haven't used: a method with no `self`,
called on the type instead of on a value. It's how you write "make a `Money`
from this text", which brings us to converting between types.
