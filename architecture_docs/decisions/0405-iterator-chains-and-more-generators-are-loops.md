# ADR-0405: Iterator chains and more generators are loops

Status: Accepted. Extends ADR-0298 and ADR-0404.

## Context

A generator function whose body steps through ranges and other simple loops
gets a frame: a class that keeps its place in fields, so asking for an item is
a method call. Only a plain `for` loop over a direct call used the frame. In
every other place the generator ran on a stack of its own, at 1,000 to 3,000
ns an item, and each adapter around it (`map`, `filter`, `take`) added a boxed
`Step` for each item.

## Decision

**A chain is one loop.** A `for` loop over `map`, `filter`, `take`, `skip`,
`take_while`, `skip_while` and `enumerated` calls owns the innermost iterator
and the counters of the adapters, and runs their steps itself. Each operand of
`zip` and `enumerate` is read the same way. The checker makes the plan,
because only it knows that each call is an adapter of `iter.Iterator`. The
source and the arguments are evaluated once, in their written order, before
the first item. A lambda is written in place of its call only when its items
are copied and nothing can change its captures. Otherwise the loop calls the
closure made where the chain was.

**A call that reads to the end is a loop.** `collect`, `count`, `fold`, `any`,
`all` and `find` run as a loop in front of the statement that holds them. The
call moves only when the statement evaluates nothing before it that could
tell: literals, and names the call cannot change. Behind `and`, `or`, a
conditional or a `while` condition it stays a call.

**A chain in a variable moves to its reader.** The variable must be read once,
by something that consumes it. The source is still evaluated where it was, and
so is every argument, except functions and lambdas over fixed names.

**More generators have frames.** A frame can hold tuples, step through lists,
`enumerate(list)` and other generators, bind tuples, check `assert` and
`invariant` clauses, and hand over a list or text it built. A list element is
read where the list holds it. A frame whose items are tuples of numbers keeps
the parts in fields: `__aura_advance` says whether there is an item, and
`__aura_take` returns it, so no item is boxed. Where the frame pass needs the
type of an expression, it asks a check of the module as written.

**A frame stands in for the generator.** Where the program only asks a
generator for items, the call builds the frame instead. This covers iterator
methods, loops, comprehensions, builtins that read an iterator, and a variable
that every read uses in one of those ways. Any other use keeps
`iter.Generator[T]`, because the type can be seen there.

The original functions stay in the module, so the errors a program gets are
those of the code as written. When a form does not check, the generator the
error is in keeps its slow form and the others are tried again. A module whose
chains do not check as loops is checked with them as written.

## Consequences

- A trap in a generator or an adapter's function names the functions of the
  program, without the adapters' `next` calls.
- These still run on a stack of their own: a generator in a field, one a
  function returns or takes as an ordinary argument, one whose body uses
  `match`, `with`, `view` or a lambda, and one that is generic or a method.
- `chain` and a `next` call in the program still make a `Step` for each item.
- A module that uses these forms is checked more than once.
