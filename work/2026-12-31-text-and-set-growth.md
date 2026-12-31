# Text appends in place and set removal

The feature tests of the Rust comparison suite found two operations whose cost
grew with the size of the data. ADR-0393 has the design.

Times for the whole program, on one 4-CPU Intel cloud machine:

| Program | Before | After |
|---|---|---|
| 80,000 appends of an f-string to a class field | 1.1 s | 0.007 s |
| 80,000 appends of 8 bytes through a view of a field | 1.4 s | 0.005 s |
| 80,000 to a field of a list element | 2.4 s | 0.018 s |
| 80,000 to a field of a dict entry | 2.5 s | 0.025 s |
| 40,000 `set.discard` | 5.0 s | 0.011 s |

Four times the appends now take about three times as
long, or less.

## Also fixed

A built program that looked up a missing key in a `SortedMap` stopped with an
internal error after its last line. A boxed `Lookup` or `Result` that goes into
a slot is read out in two branches, and only the first released the arguments
of the call. The `missing_lookups_release_their_arguments` fixture covers it.

## Left

- `logs[0].text += logs[1].text` still copies: the added value reads the list,
  so the compiler takes the mutable loan only for the store.
- `aura run` copies the text for each append to a field.

## For the changelog

- Adding to a `str` in a class field, a list element or a dict entry appends to
  the text in place in built programs. A loop of appends took time that grew
  with the square of the length.
- `set.remove` and `set.discard` take constant time on average. They took time
  in proportion to the size of the set. The order of the members is as before.
- Fixed: a built program that looked up a missing key in a `SortedMap` stopped
  with an internal error at its end.
