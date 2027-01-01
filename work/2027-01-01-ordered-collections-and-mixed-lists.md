# Ordered collections, mixed lists and fields deep in objects

## Goal

Codex's 30 suite programs showed `script_interpreter` 7.5 times slower than ordinary
Rust. The round before left three cases slow: a sorted set and a heap of a class with
its own `Ord`, and lists of two types. Find the general causes and fix those. No suite
program changed.

## Causes and changes

- **A call that changes fields of an object in a field**, `write(self.env, self.store)`,
  took the objects out and put them back when another argument was released after the
  call. Releases now wait behind the ends of the lends they are apart from, and the
  call gets the objects where they lie.
- **`frames[f].bindings[s].current = value`** took every object on the way out of its
  list. A loan that is only written now puts the new box into its slot.
- **Reading a flag or a text at the end of such a path** copied an object. It now
  reads through loans.
- **A method that only compares fields**, such as a hand-written `lt`, made its caller
  push a record for error messages. It can report no error, so the record is not
  needed, and a small one joins its caller. `Heap`'s own test of two items joins the
  loop that calls it.
- **`Heap.pop`** compared twice a level. It now goes down with one comparison a level
  and looks for the item's place from the end. Equal items leave in the same order
  as before.
- **`SortedMap` and `SortedSet`** kept up to 11 keys in a node, and moved a child out
  of its list and back to rebalance. A node now keeps up to 31, and children stay
  where they are.
- **A list of `int64 | str` or `Book | Coffee`** took two calls for each element read.
  The box of a union now shows its member and that member's word in the words generated
  code already reads for lists and texts. Every write refreshes them, and sharing or
  freezing the box drops them. A list keeps an appended union in its box.
- **`text.byte_len()`** called the runtime. It now reads the length from the box.

## A defect found on the way

`aura run` stopped with "tuple element has already been moved" when a tuple held
`None` in a generic function. `SortedSet.remove` on a class with its own `Ord` did, for
about one removal in seven. Built programs were right. Version 0.19.0 has it too.
`tuple_elements_that_are_none` and `ordered_collections_of_large_sizes` cover it.

Another one is not fixed here: `size(notes[0], change(notes))` passes the check, and then
neither runs nor builds. It is with the thread for programs that check but do not build.

## What is left

- An enum with a text or a list in a variant still lies in a box. It is the main cost
  left in `script_interpreter`. Keeping its tag and payloads in words needs owned
  handles inside enum words, as unions have them, which is a change of its own.
- A method that calls a method of an object in a field still makes a small box for the
  lend once per call. It is about a fifth of the sorted set's time.
- Every object in a list is a box that points to its fields, so each comparison in a
  heap reads memory twice.

## Results

Time in the program, four CPUs, built with the fast profile (no link-time
optimization, so a release build differs a little). Rust is the suite's ordinary version.

| Program | Before | After | Rust | After, against Rust |
| --- | --- | --- | --- | --- |
| `script_interpreter` 384 | 0.71 s | 0.59 s | 0.073 s | 8x |
| `heap_of_objects` | 0.39 s | 0.31 s | 0.038 s | 8.2x |
| `sorted_set_window` | 0.96 s | 0.73 s | 0.036 s | 20x |
| `union_number_or_text` | 8.6x | 0.27 s | 0.046 s | 5.8x |
| `union_of_objects` | 7.6x | 0.18 s | 0.028 s | 6.3x |

The small programs in Codex's findings gained more: 2.10 s to about 0.25 s, 0.95 s to
0.12 s, 3.96 s to 0.25 s and 1.73 s to 0.6 s. Build times did not change.

## Checks

- The compiler's library tests with Z3 on `PATH`: 548 proof tests pass. Of the 3,151
  others, `package_io_helpers_cover_local_error_paths` fails because the container runs
  as root.
  `maintained_example_tree_public_paths_do_not_panic` ran past its 10 s limit for one
  example while other checks ran, and passes alone (that example takes 7 s in a debug
  build, and runs as fast as before).
  `moved_payload_append_can_lend_a_field_across_an_empty_variant_release` expected a
  copy that is no longer needed; it is updated, and the new sample
  `moved_payload_beside_a_drop_hook` checks the order of the releases.
- Without a solver on `PATH` many proof tests skip themselves and still count as
  passed. Check `which z3` before trusting that result.
- 2,190 runtime tests pass.
- All 1,353 run-pass samples build and print what they should, and all 286 run-fail
  samples fail as they should.
- `aura verify --std collections` proves 107 of 107 checks.
- 299 random programs and 169 samples give the same output from `aura run` and from a
  build whose runtime overwrites freed memory. Two of the samples were compared with
  shorter loops, because the interpreter passed its time limit.
- Formatting, clippy on all targets, the coverage configuration, and the identity tests.

## Text for the changelog and the task board

This branch leaves `CHANGELOG.md` and `work/task-board.md` alone. For the pull request
that updates them:

> - Heaps and sorted maps and sets of a class with its own `Ord`, and loops over lists
>   such as `list[int64 | str]`, are faster in compiled programs.
> - Passing `self.a` and `self.b` to a function that changes them, and reading or
>   writing `rows[i].items[j].field`, no longer takes the objects out of their places.
> - `aura run` no longer stops when `SortedSet.remove` takes an object out of the set.

> ## Ordered collections and mixed lists (in review)
>
> - Target: close the slow cases left by the third round.
> - Done: the causes in the
>   [work note](2027-01-01-ordered-collections-and-mixed-lists.md).
> - Remaining: a pull request after the third speed PR, and enums with texts in words.
