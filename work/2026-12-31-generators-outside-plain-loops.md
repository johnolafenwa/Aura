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

`iterator_generic_sum` stays at about 450 ns. Its time is in generic code, not
in the iterator.

## Still slow

| Shape | Time for one item (ns) |
| --- | ---: |
| a generator in a field, or returned by a function | about 1,030 |
| `chain` of two generators | 595 |
| `match g.next()` in a loop of its own | 178 |
| a chain that starts with `items.into_iter()` | about 170 |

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
- 12 programs with errors in generators give the same errors as before.
