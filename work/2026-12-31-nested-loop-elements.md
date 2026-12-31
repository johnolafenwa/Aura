# Wrong Results in Nested Loops

A checked `aura build` of ordinary code could read freed memory and print a
wrong number or crash, while `aura run` was right:

```aura
for group in groups:
    for chunk in group.chunks:
        sum += chunk.offset
```

It happened when `Chunk` had a field that keeps its class out of a list's
own storage, such as an enum with a payload. 0.18.0 and 0.19.0 have the
defect. 0.17.0 and earlier do not, back to 0.9.0.

## Cause

Generated code lends an element of a list where the list keeps it instead of
copying it. The element of a list in a field, such as `self.chunks`, stays
lent after the lend of the field ends, because the field's own list is lent
and goes back unchanged.

When the instance is itself a lent element, as `group` is here, a lend of
its field copies the list, and the lend's end frees the copy.
0.18.0 began to lend `group` when a loop reads one of its fields. The inner
analysis still took the lend of `group.chunks` for one in place, so `chunk`
named an element of the freed copy.

## Change

- `native_codegen_elements.rs`: an element of a part of a lent element or
  payload is copied before the lend of the part ends. The analysis of `str`
  elements gets the same rule. No wrong result was seen there, since a copied
  list shares its text with the original.
- Searching for related cases found a much older defect, in 0.9.0 already:
  `items[i].inner.key()` stopped with "a value was read after it moved out"
  when `inner` is a class with a `str`, list or other boxed field. It never
  read bad memory. The runtime moved `inner` out for the call and then read
  the whole instance to put it back. It now reaches the field in its block in
  one step.
- The search also found a second read of freed memory, in 0.15.0 to 0.19.0:

  ```aura
  view x = items[i]
  print(x.inner.key())
  print(x.id)
  ```

  When `x` and `inner` are classes of scalars, the list keeps their bytes in
  its own storage. The lend of `inner` for a read-only call moved it out,
  which changed the list to another form and freed the storage that `x`
  names. Such a lend now copies the record and leaves the list alone.
  Mutable loans do not keep the address, and tests of them pass.
- `native_codegen_classes.rs`: since 0.18.0, `aura build` refused
  `lines.append(Line(label=Label(...)))` with "cannot place field `label`"
  when `Label` holds a `str`. An append writes the fields of a new instance
  straight into the list, and it chose to before checking that it can write
  each field. It now checks first, and builds the instance otherwise.
- Module constants had two defects. A lend of a field of a constant copies
  the field, since taking it out would change the constant.
  - A loop over a list of lists in a constant read an element of that copy
    after the copy was freed, in 0.12.0 already. The existing fixture
    `method_slow_paths_continue_in_the_body_copy` does this, and it fails on a
    runtime that overwrites freed memory. The end of such a lend now copies
    the elements read from it first.
  - A lend of a whole element, or of a field reached through two selections,
    did not check for a constant and stopped a program that only reads with
    "a module constant cannot change", in 0.9.0 already. `lend_copy` now
    decides for every lend whether to copy.
- `aura_direct_runtime_init` freed the task state while the runtime call that
  did so still counted itself there, so every program changed 8 freed bytes
  at its start. The state now goes first.
- `mir.rs`: a built program stepped the variable that holds a `Range` as its
  loop ran, so `for a in r:` a second time ran zero times, and a range that a
  caller owned was freed twice. 0.9.0 already has the defect. The loop now
  steps a copy. The fixture `range_values_loop_again` covers it.

## Why Tests Missed It

- The unit test of the 0.18.0 change checked that the outer element is lent.
  It did not look at the inner element.
- Compiled fixtures loop over nested lists, but their inner classes hold only
  scalars and text. Those stay in the list's storage, which the copy shares
  with the original.
- A read of a freed box returns the old value until something reuses the
  block, so a program with this defect can pass.

## Tests

- A runtime built with debug assertions fills every block it frees with a
  pattern. Every compiled fixture and example runs on such a runtime in CI, so
  a read of freed memory now fails there each time. A release runtime does not
  change.
- `nested_loop_over_a_lent_elements_list`, `method_call_on_a_field_of_an_element`,
  `method_call_on_a_plain_field_of_an_element`,
  `append_an_instance_that_holds_text_in_a_field`,
  `nested_loop_over_a_constants_lists` and
  `nested_loops_over_every_kind_of_field` fail before this change.
- Unit tests cover the rule for elements, payloads and `str`, and the
  runtime's field moves.

## Checks

- About 600 generated programs compared `aura run` with `aura build` on a
  runtime that overwrites freed memory. They loop over random nested lists,
  dicts, options, enums and classes, by value, by view, by index and with
  `mut`, and over module constants. With all the fixes, none differ. The ones
  that do not build are the two forms under Left Over.
- All compiled fixtures give their expected output on that runtime, except
  `scheduler_mixed_wakeups`, whose cancellation step also gives another
  value on 0.19.0 on the machine used here.
- All 1,946 runtime unit tests pass. Of 3,378 compiler unit tests, two did not
  pass at first, and neither touches this change.
  `package_io_helpers_cover_local_error_paths` fails when tests run as root.
  `stability_report_finds_a_proof_near_the_limit` measures time in
  milliseconds; it failed on a busy machine and passed alone.

## Left Over

Two forms run under `aura run` but `aura build` refuses them with AU2999.
Both are in 0.16.0 already, and neither makes a wrong program:

- a match on a union field of a class in an enum payload of `items[i]`:
  "has no concrete payload layout"
- a match on an optional enum field narrowed through `view x = items[i]`:
  "ends parent loan before its child"
