# Programs That Check But Do Not Build

The large programs of the Rust comparison suite hit seven programs that
`aura check` accepted and `aura build` refused. One was fixed with the nested
objects work. This change fixes the other six, and the ones a new generator
found. The rules are in
[ADR-0417](../architecture_docs/decisions/0417-what-a-match-and-a-loop-hold.md),
the generator in
[ADR-0418](../architecture_docs/decisions/0418-generated-programs-must-build.md).

## What the Generator Found

- Two arguments of one call, one lent as `mut` and one read, from one list.
- A loop over a list made from an element, whose body uses the element.
- `match mut` on a list element, and the arms beside it that bind nothing.
- Views that end in only some branches, at every depth of nesting.
- An optional tested again after it was proved.
- A `Copy` field of a viewed list's element as an argument, which failed when
  the program ran.
- A view used only in a loop's header.
- Two parts of one viewed object in one call, and `match mut` on a field of a
  view.
- A bare `match` arm that changes the list element whose optional it matched.
- `return (parts[0].copy(), parts)`, and the same in a constructor, an enum
  variant, a list or a dictionary.
- `view whole = node`, then `view leaf = whole.leaf`, then a write to
  `node.other`.
- `add(parts[1], parts[1].copy())`, where the first parameter is `mut`.
- `view leaf = node.leaf`, then a loop, slice, `sum`, `max` or `sorted` over
  `node.leaf.xs` while `leaf` is in use.

## Found by the Machine Learning Programs

- A lambda or local function that names a constant of its module captured it
  as if it were a local. It now names it as any function does.
- `try fs.read_bytes(path).map_err(message)` kept the result type open. The
  named function decides it.
- `record["a"].clone()` on a `dict[str, str] | None` proved not `None`. The
  element is lent from the payload of the union.
- `return rule.pattern is not None and rule.pattern.fits(text)`. The left side
  of `and` and `or` used as a value now branches as a condition does, so the
  right side keeps the proof. The checker had the same gap for
  `names is not None and names[1].len() > 0`.
- `names[1].len() + longer(names)`, where `longer` changes the list, and
  `leaves[0].size() + push(leaves[0].xs, 3)`. The loan the first operand took
  ends before the call.
- `leaf.opt is None or leaf.opt > 2` on a matched or viewed `leaf`, in an `if`.
- `view values = shelf.boxes[0].values` and then `return view values[best]`.
  The callers' contract left out the index, since it did not know that
  `values` is a list.
- Statements after a `match` or `if` whose arms all leave. The checker gives
  them no types, so the build no longer lowers them.

## Found While Fixing Those

- `cells[0] = value` and `counts["a"] += 1` on an optional collection proved
  not `None`. The checker dropped the proof before it looked at the write. The
  write is inside the payload, so the proof now stays, as the manual says.
- `push(cells)` with such a list and a `mut` parameter. `aura run` ran it, and
  the build refused it.
- `names[1].starts_with("b") and longer(names) == 4`, and the same with a
  conditional or `match` expression. The first operand's loan ends before the
  branch when a call in it changes the list.
- `shelf.items.len()` in `for box in mut shelf.boxes`, where `shelf` is itself
  the element of a `mut` loop or a mutable view, and a second `mut` loop over
  `shelf.items` there. The loan rules compared the collection the element came
  from, so two fields of one element looked the same. They now compare paths
  through the element.

## Facts That Outlived a Call

The checker kept a proof that a value is not `None` after a call in the same
statement or loop had set it to `None`. `aura run` stopped at the use. A build
mostly refused it, but after a method call, such as `h.p.n = h.clear()`, it
built, and the program read or wrote the old value or crashed. The checker now
ends the proof

- for the target of an assignment whose value ends it,
- for what follows an operand of `and` or `or` that ends it,
- for every pass of a comprehension or a `while` condition that ends it, and of
  a loop body that ends with a different proof about the same place.

A test of a list element, such as `hs[0].p is not None`, was taken for a tuple
position and proved the element. The manual says that an index proves nothing.

## Reads Beside a Shared Loan

`entries[i].name.len() + len(entries)`, where `match mut` holds `entries`. The
loan of the element that the statement took itself kept its mutable parent from
being read. In MIR a shared loan now lets its parent be read, and still stops a
write.

A view the program writes is another matter. ADR-0038 suspends a mutable view
whole while a view taken from it is live, so `shelf.items.len()` through the
mutable view `shelf` is refused beside `box`, a view of `shelf.boxes[1]`. The
message advised the view the program already used. It now names `box` and says
to take a view of each part.

## The First Large Machine Learning Applications

Eight reports. One, a narrowed field passed to a `mut` parameter, already
worked. The others, with what they had in common:

- **Names in an imported module.** Four faults, all from lowering an imported
  module with something of the entry file. The type of a narrowed local kept
  its short name. The prelude's `Result` methods were missing unless the entry
  file used them too. A function passed to `group.start` was looked up in the
  entry file first. A function of the entry file named `enumerate` or `zip`
  hid the builtin one from every module, which nobody had reported.
- **`value = change.value` inside `for change in edits`.** The build moved the
  field out of an element the list keeps. It failed for every field that is
  not a copy, and with `enumerate`, `zip` and unpacked pairs. The local now
  shares the field, as it does for a parameter.
- **A proved value used in a loop with a `match`.** Lowering emits an edge for
  "no arm matched" even when the arms cover every variant. The ownership pass
  leaves that edge out and the loan validator followed it, to a loop where the
  value had been released. Both now leave it out.
- **`total(sources[0].map[0:4])`.** The mapping's handle was read at the place
  `sources.0.map`, which names a tuple position. The element is now lent for
  the read, also from a dictionary.
- **A local `metrics.au`.** The standard library wins over a local file with
  the same name. That stays, and the error for a name the standard module
  lacks now says that the file was not read.

## Two More Random Programs, Joined Text, and Tuple Keys

- `mix(item.by["b"], item.by["b"].twin())` in a `mut` loop over what holds
  `item`. The element's loan begins after the other arguments, but not where
  both were lent through one loan of `item.by`. Now only the loans that nothing
  else uses begin later. The same call outside a loop already built.
- `for leaf in mut leaves` while a view of an element is used after the loop.
  The checker looked at other loops and matches there, not at views, and the
  build refused the program. The checker now refuses it, as it does any other
  change to a viewed list.
- `match own str.from_bytes(data[i:i + 1])` whose text goes to a list that is
  only joined. One shortcut keeps such a list as the text joined so far. The
  other appended to it as a list, and the program stopped with AU4001. The
  second now leaves lists of the first kind alone.
- `table[(1, 2)]` read from a dictionary with the key `(uint64, int64)`. The
  read made the key as `(int64, int64)`; writes and `get` did not. The key of a
  read now takes the dictionary's type too.

## Builds That Never Ended, and Loops Left Early in a `match mut` Arm

Found by the random `match mut` programs of another session.

- The loan check records which places a value borrows. A `match mut` in a loop
  builds its value again from payloads borrowed out of the place it matched and
  stores it back. The check then recorded that the place borrows its own
  payload, on the next pass the payload of that payload, and so on without end.
  A store that puts a place's own parts back now leaves the record as it was.
  The same held for a store through a loan, as in a `match mut` of a loop's
  element in an arm of an outer `match mut`.
- `for i in mut items: i += try step(i)`, where `items` is a payload of an open
  `match mut` arm, and `return` in such a loop, failed in `aura run` and
  `aura build`. The exit stored the arm while the loop still held `items`. An
  exit now ends the loans an arm opened before it stores the arm. The error
  edge of such a `try` leaves the function by itself, as it does under a lock.

Checked with about 100 random programs of that generator against its Python
model, run and built, half of them with `return` in the loops.

## Names and Variants Refused as Unknown

Found by the machine learning programs, 2027-01-01. The checker refused these
with "unknown name", so they never reached a build.

- `check([item.name.clone() for item in items])`, where `check` borrows its
  argument. The walk that looks for a view lent by an argument read the
  comprehension's result without its clause targets in scope. The same walk now
  binds the pattern names of a `match` in an argument and narrows the arms of a
  conditional. A view an arm lends out of the matched value counts as a borrow
  of that value, so changing it through another argument stays `AU3002`.
- `return Result.Ok(4)` in a function returning `Result[int64, str] | None`. A
  built-in enum's variant takes its type arguments from the destination, and a
  union gave it none. It now takes the one member that is an instance of that
  enum, and so does a generic enum of the program. With several such members
  the error is `AU2011` and says how to name one.

## Names That Are Also a Module's Name

Found by 30 more programs of the benchmark suite, 2027-01-01.

- `def label(source: Heading)` read `source.anchor` as the function `anchor` of
  a module `source`. A parameter now hides a module of its name, in functions,
  methods, local functions and lambdas.
- The same happened in a module that does not import `source`, when the
  program's entry file does. The entry file's imports no longer reach into
  other modules.
- `parser = Parser(...)` in the module `parser`, followed by `parser.parse()`,
  made the compiler panic: lowering took the local for the module itself.

## An Element Lent While Its List Changes

`size(notes[0], change(notes))`, where `change` takes `mut list[Note]`, passed
the check, stopped in `aura run` and did not build. `notes[0].text`, a field and
a whole list in the same position were refused already. The element now is too,
with `AU3002`. A Copy element is read out first and stays allowed, and so does
an element written after the call that changes the list. An element passed as
`mut` failed the same way; it is refused only when what holds it changes, since
`put(rows[0], rows[0].pop())` works.

## Another Field Written in an Arm of `match mut nodes[i].maybe`

Found by seed 7013 of the program generator. The build's loan check forgot what
the arm had proved about its payload when the arm wrote `nodes[1].kind`: both
have the list as their source. Each proof now also records the slot and field it
is about, and a write through another slot or field leaves it alone. A proof
about one element no longer serves for another either.

## The Build That Did Not End

LLVM inlines a function the compiler marked at every call, whatever its size,
and Aura looked at each function alone. In the neural network program five
marked methods call each other in loops, and `main` grew to two million
instructions. A mark is now taken off where a function, with the marked ones it
calls, would bring more than 16,384 instructions. The largest in the 90
benchmark programs brings 9,400, so none of them changes. The program builds
in 14 seconds with a debug compiler.

## Known and Not Fixed

- `match whole.maybe:` with `case Leaf as leaf`, where one arm uses `whole`
  and the other writes a sibling field in the statement that last uses `leaf`.
  The build still holds all of `whole` there.
- `take(parts[0].copy(), parts)` with two owned parameters is refused by the
  checker, which reserves `parts` for the whole call. Name the copy first.
- `view mut s = shelf`, `view mut box = s.boxes[1]`, and then
  `print(shelf.items)` once `s` is no longer used. The checker ends `s` at its
  last use. The build keeps it for as long as `box`, which was taken from it.
- `x = 1 if c else p`, where `p` is `int64 | None`. The checker gives `x` the
  union type, and the build takes the type of the first arm. It works with the
  type written on `x`.

## Refused by a Rule of the Language

- `NAMES[kind].len()` with an upper-case constant is AU2001. Brackets before a
  `.` are type arguments when the name before them starts with an upper-case
  letter (Grammar, "Explicit Specialization"). `NAMES[kind + 0]`, or naming the
  element first, works.
- `clone()` on a `Result` or any other enum is refused by the checker. Enums
  have no `clone`. An earlier version of this note said that the checker
  accepted it, which was wrong.

## Slow Builds of Nested Loops

A 12-line function with three nested loops over dictionary entries took about
30 seconds to build with a debug compiler. The compiler copies a loop for
while its lists qualify for the fast path, inner loops first, so each loop
around another doubled the copies: eight of the innermost body, which LLVM
grew to 148,000 lines. It now stops at four, and the build takes 12 seconds.

Of 90 benchmark programs, 88 build to the same loops as before.
`regex_match` runs 1.6% more instructions and `spreadsheet` 0.2%, and neither
takes measurably longer.
