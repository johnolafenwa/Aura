# Element Fields in Loops and JSON Encoding

The Rust comparison suite measured the combined speed branch at 3.1 times
ordinary Rust by median. This note covers three of its slowest programs.
The programs are unchanged.

## Causes and Fixes

**`image_resize`: a copy at every step.** `for offset, weight in
enumerate(window.weights)` reads one weight a step. `window` is itself an
element that its list lends to the loop, and generated code copied any part
of such an element before it used the part. So each step copied the list,
read one number and released the copy. A part that one operation only reads
is now lent where it lies (`lend_element_field` in `native_codegen.rs`). The
runtime path, for an object not kept in its layout, still makes a copy and
releases it when the read ends.

**`mark_sweep`: a branch turned the fast path off.** Generated code follows
a view such as `view mut object = self.objects[slot]` to its place once, when
it begins. It did so only for a function whose every use of the view it
knew, and `if object.marked` was not on the list: a branch names the field in
the block's terminator. One such branch made every use of the view walk the
path by name at run time. A branch now counts as a read of the field.

**`json_write`: small dicts.** A derived codec built a dict, a list or a
variant for each value, and `json.dumps` then sorted and walked them. The 10%
lost since 0.19.0 was in inserts into these dicts, spread over several
functions. The dicts are gone instead: `json.__aura_encoded` walks the object
once and writes the document's tape. See
[ADR-0407](../architecture_docs/decisions/0407-derived-codecs-read-a-document-in-one-pass.md).

## Numbers

Medium size, median in milliseconds, all versions run in turn on one
processor. `json_write` and `json_typed` have nine runs each, `mark_sweep`
three and `image_resize` five.

| Program | Before | After | Ordinary Rust | Ratio |
| --- | ---: | ---: | ---: | ---: |
| `image_resize` | 67,281 | 1,289 | 596 | 2.2x |
| `mark_sweep` | 8,815 | 1,397 | 113 | 12x |
| `json_write` | 850 | 420 | 67 | 6.3x |
| `json_typed` | 414 | 417 | 81 | 5.2x |

"Before" is the combined branch at 7d99074d9. For `image_resize` it is the
one figure of the earlier suite run, taken on another occasion. The machine
is shared: `json_write` alone varied from 313 to 650 ms.

## What Is Left

- `mark_sweep`: `for target in self.objects[slot].fields` copies the list
  once for each loop, about a quarter of what is left. The loop body would
  have to be known not to change `self.objects`. The rest is making and
  freeing objects.
- `json_write`: the encoder looks each field up by name, about a tenth of the
  time. Writing the text is now the largest part.

## Checks

- `element_fields_read_in_nested_loops`, `element_view_fields_tested_in_place`
  and `json_codec_encodes_in_one_pass` are new fixtures. Their output is the
  same from the interpreter before the change, the interpreter now and a
  compiled program.
- The 291 fixtures about lending, views, elements, nested objects and JSON
  give the right output with a debug runtime, which overwrites freed memory.
- `json_typed_encode_tests.rs` covers each shape and each value that gives no
  document.
- `aura verify --strict` proves every function of a small program with a
  derived codec, and lists no trusted one.
- 3,002 compiler tests, 543 verifier tests and 2,120 runtime tests pass.
  `package_io_helpers_cover_local_error_paths` fails when run as root, as it
  did before. The example-tree test was not run: it times out in a cloud
  container.
- `wide_integers_everywhere` fails in the interpreter of a debug build, with a
  call stack exhausted in a task. It fails the same way at 7d99074d9.
