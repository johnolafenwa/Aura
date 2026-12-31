# ADR-0365: A loop keeps an object that its calls only read, and the invariant of one they change

Status: Accepted.

## Context

At the head of a loop the verifier forgets every local the loop may write. It
took a method call as a write of the object the method was called on, whatever
the method does with `self`. So this loop lost the class invariant of `self`,
and with it the bound that proves the call:

```text
for i in range(self.size):
    total = max(total, self.at(i))
```

The programmer had to repeat each invariant of the class as an `invariant` of
the loop. That is not possible from another module when the fields are private.
Outside a loop the same call kept every fact.

## Decision

A call whose method is known, and takes `self` by shared borrow, is no write of
its receiver when the verifier collects what a loop writes. The call's `mut`
arguments still count, and so does a receiver the method takes as `mut self` or
`own self`. A call with no known method counts as before.

This is the rule the verifier already used for the call itself.

An object that a loop changes only through calls keeps its class invariant at
the head of the loop, when it held the invariant before the loop. Every call
that takes the object as a whole `mut` argument proves the invariant of what
it leaves, and every caller assumes it, so the last such call of a pass gives
the invariant to the next one. The same goes for the invariants of the objects
in its fields, but not for objects in lists. This holds for calls of known functions and
methods. A write of a field in the loop, a view of the object, or a closure
that captures it leaves the object forgotten, as before.

## Consequences

- The tokenizer of the inference package proves without repeated invariants,
  and four of its modules went from failed checks to none.
- A `mut` object that calls change in a loop keeps its class invariant and
  nothing else. An `invariant` of the loop names what else must hold.
- A generic function that runs such a loop builds without its checks also when
  it is used with a class that has invariants. Before, the copy for that class
  kept every proved check of the program.
