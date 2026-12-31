# Generators Outside Plain Loops

A generator ran as a loop only when a plain `for` loop called it. Anywhere
else each item cost about 1,000 ns or more, because the generator ran on a
stack of its own. ADR-0405 has the design.

## Results

The feature programs in `benchmarks/rust_suite/features`, time for one item
with a release compiler on a cloud container:

| Program | Before (ns) | After (ns) |
| --- | ---: | ---: |
| `generator_adapters` | 3,037.6 | 5.4 |
| `iterator_zip_generators` | 3,155.4 | 6.7 |
| `generator_of_tuples` | 1,615.8 | 6.9 |
| `iterator_partial_use` | 1,031.4 | 6.3 |
| `generator_text_pieces` | 1,129.3 | 106.6 |
| `generator_batches` | 41.8 | 8.3 |

Other shapes that changed:

- a generator that splits a text and yields the parts: 1,141 to 95 ns
- a generator over the lines of a text: 108 to 72 ns

Time for one `int64` item, best of 5 runs over 3,000,000 items:

| Where the generator comes from | Before (ns) | After (ns) |
| --- | ---: | ---: |
| a function or method that returns another generator | 847 | 2.4 |
| another module of the program | 869 | 2.4 |
| a variable, read with `match g.next()` | 869 | 2.4 |
| a field, read by a loop | 848 | 230 |
| a field, read with `match self.source.next()` | 842 | 231 |

`iterator_generic_sum` stays at about 450 ns. Its time is in generic code, not
in the iterator.

## Still slow

| Shape | Time for one item (ns) |
| --- | ---: |
| a generator in a field, or in a variable that holds one of two generators | 230 |
| a function that returns one of two generators | 230 |
| a generator from another module, held in a variable and read twice | 230 |
| `chain` of two generators | 595 |
| a chain that starts with `items.into_iter()` | about 170 |

## Faults found and fixed on the way

- A class that writes its own `count`, `collect` or another method of
  `iter.Iterator` in its `impl` had the method ignored where the call became a
  loop. The loops now ask whether the class keeps the trait's method.
- After an exit from a chain, `zip` or `enumerate`, the iterator was closed
  when its last item came out, or at the end of the function, and not after
  the loop body. A generator with a `with` block showed it.
- The verifier did not know a generator's `ensures` clause in loops that take
  items through `__aura_advance` and `__aura_take`.

## Checking time

`aura check` and the editor check a module as written, without the loop forms,
because they build nothing. On 10 single-file programs of 200 to 800 lines the
time is that of the branch before this work (median 1.00, worst 1.045).

A build looks for the forms, which takes more passes. A generated program of
254 lines, with 40 `yield` statements and a chain in most of its loops, takes
about 1.2 s to check for a build, and took 0.25 s before.

## How it was tested

- `fast_iteration_pipelines`, `fast_iteration_ends` and
  `fast_iteration_frames` are run-pass fixtures. Their expected output comes
  from the compiler before this change.
- 150 random generator programs ran on both compilers with 6 inputs each. No
  result differed. The generator covers chains, held chains, partial reads,
  tuples, lists, texts, traps and early exits.
- 39 more were compiled and compared with the interpreter of the old compiler.
- `generators_held_and_returned`, `generators_handed_on`,
  `generators_closed_after_the_body` and `iterator_own_methods` are fixtures
  for the second round. Their output comes from the old compiler too.
- About 450 random programs with the second round's forms ran in the
  interpreter: `with` blocks in generators, functions and methods that return
  a generator, generators in a field, and a second file. 50 were built. No
  result differed. In a built program cleanup can come earlier than in the
  interpreter, as before, so there the order of cleanup was not compared.
- All 117 run-pass programs with generators, iterators, `zip`, `enumerate` or
  comprehensions were built and gave their expected output.
- 12 programs with errors in generators give the same errors as before.
