# Dict and set keys of scalars, and entries found once

Nine feature tests of the Rust comparison suite use dicts, sets and list
searches in ways that were far slower than Rust. ADR-0394 has the design.

Times for the whole program at the `medium` size, in milliseconds, on one 4-CPU
Intel cloud machine. All answers equal those of the Rust program.

| Program | Rust | Before | After | After, against Rust |
|---|---|---|---|---|
| dict_class_key | 60 | 1,846 | 324 | 5.4x |
| text_token_merge | 35 | 855 | 125 | 3.6x |
| set_of_objects | 57 | 920 | 590 | 10.4x |
| tuple_in_dict_in_object | 49 | 812 | 453 | 9.2x |
| tuple_dict_key | 50 | 467 | 373 | 7.5x |
| view_dict_entries | 43 | 949 | 132 | 3.1x |
| dict_of_dicts | 58 | 951 | 396 | 6.8x |
| dict_of_objects_in_object | 58 | 503 | 208 | 3.6x |
| list_membership | 58 | 977 | 53 | 0.9x |

`sales_groups` had become 4 to 5% slower in the second round of speed work, because
`match mut products.lookup(...)` moved the list out of the dict at each append. At
`small` it now runs 234 million instructions, against 418 million before this
change and 374 million before that round.

## Left

- `set_of_objects`: most of the time goes to making and dropping objects that have
  an enum field, which are boxed.
- Each tuple key in a collection has an allocation for its elements. Rust keeps
  them in the table.
- Entries are found again at each use when a `try` can leave while the loan
  lives, in the body of a generator, and through a shared `view`.
- `table[(1, 2)] = x` with a `(uint64, int64)` key does not build: the literal is
  `(int64, int64)`, and generated code has no such conversion. This is older than
  the change. A typed local works.

## For the changelog

- Built programs look up dict and set keys that are tuples or classes of numbers,
  bools and enums without making a box, and hash such a key once for a test, a
  read and a store.
- A dict's entry that is edited through a `view mut` or a `match mut` is found
  once. A list, dict or object in it is no longer moved out and back at each use.
- `list.count` and `list.index` compare numbers and texts where they lie.
