# Iterators and generators

A `for` loop over a list walks values that already exist. Sometimes the values
don't exist yet. They might come from a file read a line at a time, from a
counter that never stops, or from a calculation you'd rather not run for items
nobody asks for. Python handles this with iterators and generators, and Aura
does too. The difference is that Aura writes the protocol down as a trait, so
the checker knows exactly what a loop over your type will do.

## The `Iterator` trait

The builtin `iter` module defines two things a loop needs. `Step[T]` is the
answer to "what's next?": either `Item(value)` or `End`. `Iterator[T]` is the
trait with one method, `next(mut self) -> Step[T]`. Any type that implements
it can sit after `in`:

```aura
from iter import Iterator, Step


class Countdown:
    n: int64


impl Iterator[int64] for Countdown:
    def next(mut self) -> Step[int64]:
        if self.n <= 0:
            return Step.End
        self.n -= 1
        return Step.Item(self.n + 1)


def main():
    for x in Countdown(n=3):
        print(x)
```

```console
$ aura run countdown.au
3
2
1
```

`next` takes `mut self` because it changes the iterator: each call moves the
countdown one step. It ends on `self.n <= 0` rather than `== 0`, so that a
countdown started below zero ends at once instead of counting down until
`self.n -= 1` overflows; that's also what lets `aura verify` prove the
subtraction safe. The loop calls `next` until it gets `End`, binds each
`Item` value to `x`, and runs the body. It also consumes the `Countdown`. Once
the loop has used the iterator up there's nothing sensible left to do with it,
so Aura doesn't let you try.

Sometimes you do want the iterator afterwards, for example to read a header
and then keep going with the rest. Write `for x in mut source:` and the loop
borrows the iterator instead of consuming it:

```aura
from iter import Iterator, Step


class Countdown:
    n: int64


impl Iterator[int64] for Countdown:
    def next(mut self) -> Step[int64]:
        if self.n <= 0:
            return Step.End
        self.n -= 1
        return Step.Item(self.n + 1)


def main():
    mut countdown = Countdown(n=5)
    for first in mut countdown:
        print(f"first: {first}")
        break
    for rest in countdown:
        print(rest)
```

```console
$ aura run header.au
first: 5
4
3
2
1
```

The first loop stops after one item, and the second loop picks up where the
first left off, because both loops advance the same `countdown`.

## Generators

Writing a class and an `impl` for every sequence gets tedious, and the state
gets awkward fast. The countdown only needed one number, but a sequence that
walks a tree or pairs up lines from two files has to remember where it was
between calls, so you end up writing the loop inside out.

A *generator function* lets you write the loop the right way round. Declare
the result as `Generator[T]` and use `yield` to hand each value back:

```aura
from iter import Generator


def evens(limit: int64) -> Generator[int64]:
    requires 0 <= limit and limit <= 1000
    mut n = 0
    while n < limit:
        yield n
        n += 2


def main():
    for x in evens(7):
        print(x)
```

```console
$ aura run evens.au
0
2
4
6
```

Calling `evens(7)` doesn't run any of its body. It returns a generator, and
each time the loop asks for the next item, the body runs until it reaches the
next `yield`, hands over `n`, and pauses there with its local variables
intact. A generator takes `requires` clauses like any other function. This
one caps the limit at a thousand, which keeps `n += 2` far from overflow. When the body finishes, the loop gets `End`. `Generator[T]` implements
`Iterator[T]`, so everything in the previous section works on it, including
`for x in mut gen:`.

`aura verify`, the prover from [the traits
section](/book/ch10-02-traits#contracts-on-trait-methods), can follow a
generator too. Its body is checked with its `requires` clauses known. An
`ensures` clause on a generator promises something about every item it
yields, with `result` naming the item. Each `yield` checks it, and a loop
over the generator gets it for free:

```aura
from iter import Generator


def evens(limit: int64) -> Generator[int64]:
    requires 0 <= limit and limit <= 1000
    ensures 0 <= result and result < limit and result % 2 == 0
    mut n = 0
    while n < limit:
        invariant n % 2 == 0 and n >= 0
        yield n
        n += 2


def main():
    for x in evens(7):
        assert x < 7
        print(x)
```

The loop never sees the body, but the `ensures` tells it that each `x` is
even, not negative, and below the limit, so the `assert` is proved.

Because nothing runs until it's asked for, a generator can describe a sequence
that never ends. Let's number some words by zipping an endless counter with a
list:

```aura check-fail:AU2002
from iter import Generator


def naturals() -> Generator[int64]:
    mut n = 0
    while true:
        yield n
        n += 1


def main():
    for index, word in zip(naturals(), ["ant", "bee", "cat"]):
        print(f"{index}: {word}")
```

```console
$ aura run zip.au
error[AU2002]: `zip` cannot pair a collection with an iterator
```

That doesn't compile, and the reason is worth a moment. `zip` of two lists pairs elements by position, and `zip` of two iterators
pulls one item from each, so mixing the two would quietly mean one or the
other. Aura makes you choose. Here we want the lazy kind, so we give `zip` two
iterators. A list becomes an iterator through a small generator, and
`enumerate` would also do the job:

```aura
from iter import Generator


@trusted("counts without end by design; a run that asked for 2**63 numbers would overflow, and the check stays")
def naturals() -> Generator[int64]:
    mut n = 0
    while true:
        yield n
        n += 1


def each(words: own list[str]) -> Generator[str]:
    for word in words:
        yield word.clone()


def main():
    for index, word in zip(naturals(), each(["ant", "bee", "cat"])):
        print(f"{index}: {word}")
```

```console
$ aura run zip.au
0: ant
1: bee
2: cat
```

`zip` stops at the shorter source, so the endless `naturals()` is asked for
exactly three numbers. "Endless" has one honest limit, which the `@trusted`
line above `naturals` records: an `int64` counter can't count forever, and
no `requires` can rule out a caller that keeps asking. The verifier can't
prove `n += 1` safe, so we say why in the source, and the overflow check
stays in the program.

There's one rule about generator parameters that surprises people coming from
Python. The body runs after the call has returned, so it can't hold a borrow
of the caller's values. A parameter that isn't a copy type has to be `own`, as
`words` is in `each` above. Forget it and the checker tells you:

```aura check-fail:AU3002
from iter import Generator


def each(words: list[str]) -> Generator[str]:
    for word in words:
        yield word.clone()


def main():
    for word in each(["ant"]):
        print(word)
```

## Comprehensions, `collect`, and cleanup

A comprehension can take an iterator too. It builds the whole result at once,
so it collects the iterator into a list first, and `Iterator[T]` gives you that
step directly as `collect()`:

```aura
from iter import Generator


def evens(limit: int64) -> Generator[int64]:
    requires 0 <= limit and limit <= 1000
    ensures 0 <= result and result < limit and result % 2 == 0
    mut n = 0
    while n < limit:
        invariant n % 2 == 0 and n >= 0
        yield n
        n += 2


@trusted("the verifier does not carry a generator's `ensures` into a comprehension yet")
def main():
    print([x * x for x in evens(7)])
    print(evens(5).collect())
```

```console
$ aura run collect.au
[0, 4, 16, 36]
[0, 2, 4]
```

`evens` is the contracted version from earlier. A `for` loop over it knows
each `x` is between 0 and the limit, but a comprehension doesn't pick up the
generator's `ensures` yet, so the verifier can't prove that `x * x` fits.
The `@trusted` line on `main` says so, and the multiplication is still
checked when it runs.

A generator that is paused at a `yield` might be holding a file open inside a
`with` block. If the loop stops early, the generator is closed: its paused
`yield` returns as a bare `return` would, so its `with` exits run once, in the
usual order. You can also call `close()` yourself when the cleanup should
happen at a particular point.

## Lazy pipelines and generator expressions

`collect()` is one of several methods every iterator has. The others build
pipelines that stay lazy: `map` transforms each item, `filter` keeps some of
them, `take` stops after a few, and consumers such as `count`, `any`, and
`find` read only as far as they need to. Because nothing runs until you ask,
a pipeline over an endless generator is fine as long as something stops it:

```aura
from iter import Generator


@trusted("every run stops long before the counter nears 2^63")
def naturals() -> Generator[int64]:
    mut n = 0
    while true:
        yield n
        n += 1


@trusted("the squares are of the first few naturals, far below 2^63")
def main():
    odd_squares = naturals().map(lambda n: n * n).filter(lambda n: n % 2 == 1)
    print(odd_squares.take(4).collect())
    print(naturals().find(lambda n: n * n > 50))
```

```console
$ aura run pipeline.au
[1, 9, 25, 49]
8
```

A generator expression writes the same pipeline in comprehension form. It
looks like a list comprehension in parentheses, and it produces items one at
a time instead of building a list. As the only argument of a call it needs
no extra parentheses:

```aura
@trusted("four small prices, so doubling and summing them cannot overflow")
def main():
    prices = [12, 7, 30, 4]
    print(sum(p * 2 for p in prices if p > 5))
    print(any(p > 25 for p in prices))
    cheap = (p for p in prices if p < 10)
    print(cheap.collect())
```

```console
$ aura run genexp.au
98
true
[7, 4]
```

`any` stops at the first price above 25, and `sum` reads every item. A
generator expression over a list copies the list when it is created, so
`prices` is still yours afterwards.

## Making your own types iterable

`Countdown` was an iterator itself. More often you have a container, like a
playlist, and you want `for song in playlist:` to work without the playlist
having to keep track of a position. The `IntoIterator[T]` trait covers that
case. Its implementation says which iterator the value turns into, through an
*associated type* called `Iter`, and `into_iter` builds one:

```aura
from iter import Generator, IntoIterator


class Playlist:
    songs: list[str]


def play(songs: own list[str]) -> Generator[str]:
    for song in songs:
        yield song.clone()


impl IntoIterator[str] for Playlist:
    type Iter = Generator[str]

    def into_iter(own self) -> Self.Iter:
        return play(self.songs)


def main():
    playlist = Playlist(songs=["Intro", "Theme", "Outro"])
    for song in playlist:
        print(song)
```

```console
$ aura run playlist.au
Intro
Theme
Outro
```

The `type Iter = Generator[str]` line fixes the associated type, and inside the
implementation `Self.Iter` means that type. The trait requires `Iter` to be an
`Iterator[str]`, so the checker rejects an implementation whose `Iter` isn't
one. A `for` loop over a `Playlist` calls `into_iter()` for you, and so do
comprehensions, `enumerate`, and `zip`.

A generic function can accept anything a loop can consume by bounding its
parameter with `IntoIterator`:

```aura
from iter import IntoIterator


def longest[S: IntoIterator[str]](words: own S) -> str:
    mut best = ""
    for word in words:
        if len(word) > len(best):
            best = word.clone()
    return best
```

`longest(playlist)` works for a `Playlist`, and for any other type with an
`IntoIterator[str]` implementation. A `list[str]` has one, so
`longest(["oak", "willow"])` works too. The call takes ownership of the list,
because `into_iter` consumes its receiver. Your own traits can declare associated
types the same way; the [Manual](/manual/generics-and-traits#associated-types)
has the details.

We've now written traits that the compiler resolves ahead of time. The last
piece of this chapter is what to do when it can't: a list whose elements have
different types, where the set of types isn't known in advance.
