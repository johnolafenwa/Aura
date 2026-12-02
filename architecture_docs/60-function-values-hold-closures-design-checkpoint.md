# Function Values Hold Closures: Design Checkpoint

Status: **Proceeding.** The owner approved the work on 2026-12-02 and
chose the representation in [Decision Record](#decision-record). Defaults
not put to the owner are marked.

[Checkpoint 30](30-first-class-closures-design-checkpoint.md) made a closure
storable, but only in a `Callable[...]` type, and kept a lambda to one
untyped expression. Users reach for `def(int64) -> int64` in a field, a
parameter, a list or a result first, and get `AU2002`. This checkpoint
lets a plain `def(...) -> R` hold a closure and gives lambdas written
parameter types and statement bodies.

## Starting Point

- `def(...) -> R` is Copy and Transfer. It holds a named function or a
  capture-free lambda.
- `Callable[def ...]`, `Callable[mut def ...]` and `Callable[own def ...]`
  own a closure with its environment. They are neither Copy nor cloneable.
- On the direct backend every callable value, thin or not, is four words:
  a shape descriptor and three environment words. A wider environment is
  one heap block with a reference count, shared by copies. The descriptor
  already has `retain` and `drop` adapters. The MIR interpreter holds
  every function value behind an `Arc`.
- A lambda takes its parameter types from context and has one expression.
  A local `def` has a written signature and a statement body.

## A. What A `def` Value Holds

**A1. A `def(...) -> R` holds a Shared closure (owner's choice).** A
closure converts to a `def` type at every site where a closure packs into
a `Callable` today: an annotated binding, an assignment, an argument, a
constructor field, a typed collection element, a `return`, and each arm
of a conditional or `match` expression. The closure must:

- be Shared: its body only reads its captures
- own every capture: no `[value]` or `[mut value]` loan
- have Transfer captures, so the value stays Transfer
- capture no shared mutable handle (Section B)

A Mutable or Consuming closure keeps `Callable[mut def ...]` or
`Callable[own def ...]`, and the diagnostic says so.

`def` stays Copy. Copying a value that holds a closure shares its
environment and adds one reference. The last copy to go releases the
captures. There is no collector: every release happens at a point the
ownership pass states, exactly as it does for `str` and `list` today.

A2. A `def` holds every closure and moves when it has captures. Rejected
by the owner: existing code copies function values freely.

A3. Keep `Callable[...]` as the only storage. Rejected by the owner: it is
the gap users hit first.

## B. No Reference Cycles

Reference counting frees a value when its count reaches zero. A cycle, an
environment that can reach itself, would never reach zero and would leak.
Two rules make a cycle impossible:

1. **A `def` environment never changes after it is made.** Only a Shared
   closure converts, and a Shared closure only reads its captures. So a
   closure can never be stored into its own environment after the fact.
2. **A `def` closure captures no shared mutable handle (default).** The
   only other way for an environment to reach itself is through storage
   that two owners can both write: `sync.Mutex`, `sync.Map`, `Queue`,
   `Task`, `sync.Cell` and `sync.Atom`. A capture whose type holds one of
   these, directly or inside a field, element, payload or type argument,
   reports `AU3008` at the conversion with the capture's name. Such a
   closure can still live in an owned `Callable[...]`, which is not
   shared.

Everything else a closure can capture is owned by exactly one place: a
number, a string, a list, a class value, another `def`. Environments made
from those form a tree whose leaves were created before it, so no loop
can form. Module storage is not captured, it is named, so a closure
stored in a module list holds no reference to that list.

`sync.AtomicInt` and `sync.AtomicBool` hold only a number. They are
rejected anyway, by the same rule, to keep it one sentence.

## C. Representation And Ownership

- **C1. No new ownership rule was needed (default, confirmed by
  measurement).** On the direct backend a `def` value already has the
  four-word callable layout, and the backend retains and releases a
  callable's words by its layout wherever it copies or drops one. A
  closure stored as `def` therefore keeps the same retain and release
  points a `Callable` value had. Runs under valgrind and the runtime's box
  counts show every capture and environment block freed, including copies
  kept in lists, class fields, `copy class` fields, tuples, unions and
  task arguments.
- **C2. Environment reference counts become atomic (default).** A `def`
  is Copy and Transfer, so two tasks on two workers can hold copies of
  one environment. The captures are already Transfer, and runtime values
  already count references atomically. The environment block's own count
  now does too.
- The MIR interpreter keeps its `Arc`, which already counts copies.
- A local bound to a closure keeps the closure's own type, even under a
  `def` annotation, so a call through it stays direct. It becomes a `def`
  value when it is stored, passed or returned, and a `mut` local of a
  `def` type holds a `def` value.

## D. Typed Lambdas And Statement Bodies

- **D1. `lambda (value: int64, *, out: mut list[int64]) -> int64: ...`
  (default).** A parenthesized parameter list writes the types with the
  same grammar as a function. The result type is optional for an
  expression body. Such a lambda needs no expected function type. Where
  one exists, the written types must match it.
- **D2. A lambda whose `:` ends the line takes an indented statement body
  (default).** Inside brackets, the lexer opens the same layout island a
  block `match` uses, so the body may be a call argument, a list element
  or a dictionary value. The body ends at the first line indented no
  deeper than the line holding `lambda`. A statement body needs a result
  type, from `->` or from context.
- This replaces options B2 and B3 of checkpoint 30, which were rejected
  then for layout and grammar reasons that the layout island now solves.

## E. Cost Targets

- A call through a `def` holding a closure costs what a call through a
  Shared `Callable` costs today.
- A call through a `def` holding a named function costs what it cost
  before this work.
- Copying a `def` that holds a named function adds no runtime call.
- `benchmarks/closures` does not regress.

## F. Delivery

1. Typed lambdas and statement bodies (D).
2. Conversion into `def` with the capture rules (A, B) and atomic
   counts (C2), on both backends.
3. Manual, book, grammar, language server, ADRs 0200 and 0201, and
   benchmarks.

## Decision Record

- 2026-12-02: work approved by the owner as item 1 of the three-item plan.
- 2026-12-02: the owner chose A1, "Shared def, copied by refcount".
- 2026-12-02: the owner asked whether this is garbage collection. It is
  not. Section B records the rules that keep reference cycles impossible.
