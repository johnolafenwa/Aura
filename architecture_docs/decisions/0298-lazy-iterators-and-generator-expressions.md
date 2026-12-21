# ADR-0298: Lazy Iterator Adapters And Generator Expressions

Status: Accepted.

## Context

Iterators had a protocol (`iter.Iterator[T]`), generators, and `collect`,
but no lazy adapters. Generator expressions reported `AU2005`. Pipelines
over large or endless sources had to be written as generator functions or
explicit loops.

## Decision

### Adapters

`iter.Iterator[T]` gains default methods. Adapters return lazy iterator
classes defined in `iter.au`: `map`, `filter`, `take`, `skip`, `take_while`,
`skip_while`, `enumerated`, and `chain`. Consumers read only as far as they
need: `count`, `fold`, `any`, `all`, and `find`. Each takes the iterator by
value. Adapter callbacks are `def` values, so capturing lambdas work.

Adapter classes whose item type follows from their source, such as
`TakeIter[I]`, take only the source type. An implementation
`impl[T, I: Iterator[T]] Iterator[T] for TakeIter[I]` binds `T` through the
bound. This lets a trait default body construct them without naming `T`.

A type-parameter receiver call records its bound's trait arguments on the
MIR call, so validation and dispatch consider only implementations whose
trait arguments can match. An `Iterator[int64]` bound never dispatches to
`EnumerateIter`, which implements `Iterator[(int64, T)]`.

`iter.range_iter(start, stop, step)` and `iter.list_iter(values)` make lazy
iterators over a range and an owned list.

### Generator Expressions

`(element for target in source if condition)` is a lazy iterator. A bare
generator expression may be a call's only argument. The checker learns the
source's type, records the expression, rewrites it, and checks the module
again, as for iterator loops:

```text
source'.filter(lambda target: condition).map(lambda target: element)
```

`source'` is the source when it is an iterator, `source.into_iter()` for an
`IntoIterator`, `iter.range_iter(...)` for a direct `range(...)` call,
`iter.list_iter(list(source))` for a list, set, or span, and
`iter.list_iter([item for item in source])` otherwise. A tuple target
unpacks the item with a `match` expression. The direct argument of builtin
`any` or `all` becomes the iterator's own short-circuiting method. A
builtin reduction (`sum`, `min`, `max`, `sorted`, `reversed`, `list`) of
any iterator collects it first.

Only one `for` clause is supported, `AU2232`. Several clauses need a
generator function. A generator expression outside a function body or a
lambda expression body also reports `AU2232`.

The rewritten code is ordinary closures and method calls, so ownership,
both backends, and the verifier need no new forms. The verifier reports the
adapter calls it does not model as not modeled. A lambda written in a
`@trusted` function, including one a generator expression becomes, shares
that function's trust, so a trusted function's reason covers every line
written inside it.

Lowering adds the adapter classes and their `Iterator` methods, and the
default methods' copies on `iter.Generator`, to every program that imports
`iter` directly or through another library module. Before native code
generation, `native_codegen_reachability` drops each such library method
that no kept function names, by function name, by a specialized copy's
name, or by the method name of a member call the emitter resolves itself.
Without that pass a program that never maps or filters spent about 10%
longer in native code generation.

## Tests

- `tests/fixtures/run-pass/generator_expressions.au`,
  `iterator_adapters.au` on both backends.
- `tests/fixtures/check-fail/generator_expression_two_clauses.au`.
- `tests/fixtures/parse-fail/comprehension_generator.au`.
- `parser_tests.rs`: generator expression parsing.
- `tests/fixtures/run-pass/generator_expression_sources.au`: every kind of
  source on both backends.
- `verify_status_tests.rs`: a lambda in a trusted body shares its trust.
- `native_codegen_tests.rs`: an unused adapter method is not emitted, and
  a used one keeps its specialized copy and generic method.
