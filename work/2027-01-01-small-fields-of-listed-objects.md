# Small fields of objects a list keeps, and records changed beside a view

Three of the thirty general programs pointed at two causes.

`self.input[self.index].kind` and `book.words[i].rect` read an enum or a small
record out of an object in a list. `extract_class_field` read a number or a
text from the object's own layout, but left a field that is a plain record to
the runtime, which looked the field up by name and built a value for it. The
layout read handles the words of such a field already, so the exception is
gone. A million reads of an enum took 207 ms and of a record 417 ms; both
take 3 ms.

`wear(world.tiles[cell], plan.waste)`, with `plan` a `view`, gave up keeping
the tile as words because the call also names a number a loan selects. The
pass now leaves every value that is not such a record where the call reads it,
unless the same loan is changed by the call.

Seconds for the medium size, same machine, answers as expected:
settlement_sim 2.1 to 0.57, rill_compiler at 1,000 functions 0.44 to 0.29,
document_layout at size 100 0.067 to 0.034 (the start-up included).

## Texts a list keeps

`for name in mut names: name += "!"` appended through the runtime's walk of an
element path, which parses the path and matches each step, about 830
instructions an append. A list of strings keeps them unboxed, so its elements
have no box slot to append in. Generated code now gives the list and the
position to `aura_direct_vec_append_text`, for a list in a local, in a field,
or in an element a followed loan reaches: about 320 instructions, and 200,000
appends take 3 to 5 ms in place of 9 to 13 ms.
