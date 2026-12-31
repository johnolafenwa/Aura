# ADR-0393: Texts grow where they lie, and sets keep holes

Status: Accepted.

## Context

`text += piece` on a local `str` appends to the text in place, so a loop of
appends takes time in proportion to what it adds. Two other common forms did
not:

- `log.text += piece` on a class field, `logs[i].text += piece` on a field of
  an element, and `item += piece` through a `view mut` each built a new `str`
  and stored it. Every append copied the whole text. 160,000 appends of 8 bytes
  took 15 to 22 s.
- `set.remove` and `set.discard` closed the gap a member left by moving every
  later member and rewriting the hash table. `dict.remove` leaves a hole. A
  loop that reads a set finds its members by position, and a hole makes that a
  count from the start, so sets did not use holes.

## Decision

- **Appends in place.** Generated code recognizes a read of a `str` place,
  a `+` or an f-string that starts with it, and a store to the same place,
  with nothing in between that names the place. It appends to the text where
  it lies: in the box in the object's block when generated code can reach
  it, and otherwise at the end of a walk down the element path. The read is
  not made.
- A text whose storage a clone shares is copied by the append, as before.
  Bytes of the text itself are copied before it grows. The errors and their
  places do not change.
- When the added value reads the same list or dict, as in
  `logs[0].text += logs[1].text`, the compiler takes the loan for the store
  only after that read. This form still builds a new `str`.
- **Holes in sets.** `remove`, `discard` and the reads that consume a set leave
  a hole, and a collection closes its holes once they are more than half of
  its slots, as a dict does. The order of the members does not change.
- **Reads by position go on.** A collection with holes keeps one word: a slot,
  and how many entries lie before it. A read by position counts from there.
  Every removal keeps the pair in step. Threads that share a frozen collection
  may each store a pair, and any of them is right, because a frozen collection
  does not change.

## Consequences

- No source change is needed, and results are the same.
- `IndexedEntries::shift_remove` is gone. A position from a lookup is a slot,
  not a count of entries, for sets as for dicts.
- `aura run` still copies a text in a field for each append.

Completion: the `str_appends_where_the_text_lies` and
`set_removals_keep_the_order` run-pass fixtures. Measurements are in the
[work note](../../work/2026-12-31-text-and-set-growth.md).
