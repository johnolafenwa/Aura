# Enums, unions and heaps of classes

## Goal

Programs of the Rust comparison suite that match on enums or keep classes in a
`Heap` were tens to hundreds of times slower than ordinary Rust on 0.19.0. Find
the general causes and fix those. The benchmark programs did not change.

## Result

Milliseconds, from one session on a shared four-core x86-64 Linux host. "Now" is
the combined speed branch, so other work on it counts too. The new times and the
Rust times are medians of five runs, or one run for `score_tree` at 400,000
players. The 0.19.0 times are one run each. Read the ratios as rough.

| Program | 0.19.0 | Now | Ordinary Rust | Expert Rust | Now / ordinary |
| --- | ---: | ---: | ---: | ---: | ---: |
| petgraph_dijkstra, 3,000 nodes | 2,721 | 45 | 10 | 8 | 4.6 |
| petgraph_dijkstra, 25,000 nodes | 40,731 | 460 | 106 | 58 | 4.4 |
| rhai_script, 2 rounds | 38,741 | 115 | 39 | 29 | 3.0 |
| rhai_script, 5 rounds | not run | 277 | 90 | 66 | 3.1 |
| score_tree, 2,000 players | 10,051 | 41 | 3.5 | 2.7 | 11.6 |
| score_tree, 400,000 players | over 30 min | 27,500 | 875 | not run | 31 |

All three are still slower than ordinary Rust, and `score_tree` by far the
most. The small programs behind each cause:

| Program | 0.19.0 | Now |
| --- | ---: | ---: |
| `Heap` of a class with a derived order | 399 ms | 10 ms |
| 40,000 appends to a list in an enum | 245 ms | 9 ms |
| 2,000 lookups in a tree of 1,600 optional nodes | 1,188 ms | under 1 ms |
| Match on a union in a field | 460 ns | 5 ns |
| Read an enum field of a class in a list | 68 ns | 17 ns |
| Build and prove an enum that holds itself in many variants | 6.8 s | 1.0 s |

Builds of one large example, `tensor_metadata`, got slower on the combined
branch: 7.1 s against 6.3 s.

## Causes and changes

The design is in
[ADR-0400](../architecture_docs/decisions/0400-payloads-are-used-in-their-boxes.md),
[ADR-0401](../architecture_docs/decisions/0401-every-class-has-a-layout.md) and
[ADR-0402](../architecture_docs/decisions/0402-a-programs-own-type-names-come-first.md).

- `match mut` copied a list held in the variant before the arm changed it. The
  arm now changes the variant's own box when nothing else can see it.
- A call that only reads its arguments copied each list element, payload or
  union field it was given. It now borrows them.
- Generic classes, classes with an `init` and classes that hold themselves kept
  their fields in a map. They now have layouts. `Heap` is a generic class, so
  this is what made a heap of classes slow.
- A union in a field was turned into words with a copy of its payload at each
  read. A tree of optional nodes copied the subtree at each step.
- Reading a field that holds a variant without payloads made a new box. It now
  hands out the variant's shared box.
- The layout and proof checks of an enum that holds itself several times took
  time that doubled with each variant. They now visit each type once.
- An enum named like a class of a built-in module, such as `Node`, was taken
  for that class.
- `match mut` on a whole `mut` parameter, and a payload passed on as `mut`,
  passed `aura check` and failed in `aura build`.

## What is left

- `score_tree` takes a node out of an optional field, splits it and puts it
  back. Each step still makes and frees boxes and looks fields up by name.
- An append to a list in an enum costs about 225 ns, against about 3 ns for a
  list in a class. The time grows in line with the number of appends.
- Reading an enum field of a class in a list costs about 17 ns, against 2 ns
  for an integer field. The class keeps its own copy of the variant, so each
  read asks the runtime for the shared box.
- After a failure inside a `match mut` arm, a cleanup in a caller can see the
  arm's changes in a built program and not in the interpreter (ADR-0400).

## Checks

- 2,113 runtime tests passed.
- 3,541 compiler library tests passed. One needs a user other than root. One
  hit its 10 s limit for each example while other tests ran on the same host.
- All run-pass fixtures were built and run natively. Three differ from their
  expected output, as they did before: `io_write_builtin`,
  `scheduler_mixed_wakeups` and `task_fresh_copy_opaque_result_unobserved`.
- 60 generated programs and 7 fixtures ran with freed memory overwritten.
  62 agreed with the interpreter, none differed, and 5 were refused at build,
  which 0.19.0 refuses too.
- Clippy passed for all targets.
