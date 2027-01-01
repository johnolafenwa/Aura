# Agent Runtime Specification

An agent runtime runs plans: steps that call tools, ask a language model and
start other plans, under permissions, budgets and retries, with every action
in a log that can be replayed and resumed. The model is a scripted stand-in
and the clock is virtual, so a run depends only on its script. This file is
the only source for each version. Two versions that follow it print the same
bytes and write the same files. All code here is written for the suite.

## 1. Command Line

```text
agent_runtime <jobs> <dir>           the benchmark of section 14, then its result line
agent_runtime script <file> <dir>    run a script, print its output, exit with 0
```

`<dir>` exists. Both forms first remove `<dir>/workspace` and `<dir>/logs`
with all they hold, if they are there, and make them again, empty. The tools
work in the first. A script is UTF-8.

## 2. Values

A value is null, a bool, an int (signed 64-bit), a float, a text (UTF-8), a
list, or an object with text keys. An object is always taken in ascending
order of its keys, by bytes. The program has no other key order.

**Floats.** A 64-bit float `x` becomes a value through `number(x)`: if it is
not finite or `|x| >= 1e15` that is an overflow. Otherwise it is written with
six digits after the point, rounded to nearest with ties to even on the exact
value, trailing zeros are taken off but one digit after the point stays, and
`-0.0` becomes `0.0`. The value is the float nearest to that text, and this
text is its text form. So `2.5000004` is `2.5` and `3.0` is `3.0`.

**Canonical text** is JSON without white space: keys in order; ints in
decimal; floats as above; in texts `\"`, `\\`, `\n`, `\r`, `\t`, other bytes
below 32 as `\u00` and two lowercase hex digits, and everything else as it is.

**Reading JSON** follows RFC 8259 strictly, with these additions. A number
without point and exponent is an int. Another is a float, read to the nearest
64-bit float and then put through `number`. A failure is the byte offset of
the first byte that cannot continue a valid text, or the length of the text
when it ends too early. A few failures have their own place: a word that is
not `true`, `false` or `null`, its first byte; an int out of range or a float
that overflows, the first byte of the number; the second of two equal keys in
an object, its opening quote; a container inside 32 others, its bracket; an
escape that is not one, or half of a surrogate pair, its backslash. After a
number, the next byte is judged by what may follow a value there: in `01` the
offset is 1, in `1.x` 2, in `-x` 1. Failures are found from left to right.

**Hashes.** `crc(b)` is the common CRC-32 (reflected `EDB88320`, initial value
and final XOR all ones). `fnv(b)` is the 64-bit FNV-1a hash (start
14695981039346656037, prime 1099511628211). Both print as lowercase hex, with
8 and 16 digits.

**Clipping.** `clip(s, n)` is `s` if it has at most `n` bytes. Otherwise it is
the longest start of at most `n` bytes that ends at a character boundary, and
then `...[+K bytes]` with `K` the number of bytes left out.

**Tokens.** `tokens(s)` is what a text costs the model: each longest run of
bytes that are ASCII letters, digits, `_` or at least 128 counts its length
divided by 4, rounded up; each other byte counts 1, but space, tab, `\n` and
`\r` count 0.

**White space** is space, tab, `\n` and `\r` everywhere in this file. Upper
and lower case are changed for ASCII letters only.

**Random numbers** come from a generator with a state `s`:
`next()` sets `s = s * 48271 mod 2147483647` and gives `s`.

## 3. Tokens of the Language

| Token | Form |
| --- | --- |
| name | an ASCII letter or `_`, then letters, digits and `_` |
| whole | digits, then optionally `ms`, `s` or `m`, which multiply by 1, 1000 and 60000: times are in milliseconds |
| real | digits, a point, digits |
| text | `"` to `"` on one line, with the escapes `\"`, `\\`, `\n` and `\t` |
| block | `<<`, a name, `\n`, then lines up to one that starts with the name, without a letter, digit or `_` after it; it is a text of those lines with their `\n`. The token ends after that name |
| symbol | `{ } [ ] ( ) , ; : . = == != < <= > >= + - * / %` |

The longest symbol wins, and `<<` directly before a name's first letter starts
a block. White space and comments, `#` to the end of the line, separate
tokens. A name byte directly after a whole or real (or after its unit) is an
error, as are an unknown byte, a wrong escape, an unclosed text or block, and
a whole that does not fit 64 bits, also after its unit. A real is a value of
section 2, and its overflow is an error too. A point that no digit follows is
not part of a number.

The whole script is cut into tokens first. If that fails, the output is only
`error: line N: syntax`, where `N` is the line in which the bad token starts,
counted from 1.

## 4. Statements

A script is a row of statements that each end with `;`. A statement is parsed
to its end, then checked, then run. When it fails, one line is printed and the
script goes on after the next `;` that is outside all brackets, counted from
the statement's first token (a closing bracket too many is ignored):

```text
error: line N: MESSAGE
```

`N` is the line where the statement's first token starts. For the message
`syntax` it is the line of the first token that does not fit, which for a
script that ends is the line of the last byte (1 plus the number of `\n` in
the script). Words in quotes below are names with that spelling, and are only
special in that place. `[x]` is optional, `{x}` any number of times.

```text
model NAME "{" {"latency" W ";" | "rate" W ";" | "chunk" W ";" | "seed" W ";" | "overload" W ";"}
               {"when" E "reply" E ";"} ["otherwise" "reply" E ";"] "}"
tool NAME "{" {"about" T ";" | "schema" E ";" | "latency" W ";" | "fail" W ";" | "error" NAME ";"
               | "result" E ";"} "}"
agent NAME "{" {"model" NAME ";" | "system" T ";" | "tools" NAMES ";" | "plans" NAMES ";"
               | "approve" NAMES ";" | ("allow" | "deny") ("read" | "write" | "table") T ";"
               | "memory" W ";" | "keep" W ";" | "summary" W ";" | "clip" W ";" | "turns" W ";"} "}"
plan NAME "(" [PARAM {"," PARAM}] ")" "agent" NAME ["parallel" W]
               ["budget" LIMIT {"," LIMIT}] "{" {STEP} "return" E ";" "}"
file T T            write a workspace file: its path and its text
remove T            remove a workspace file
eval E              print the canonical text of a value
run NAME E "as" NAME ["seed" W] ["stop" W] {"answer" ("yes" | "no") "to" NAME ["after" W]}
resume NAME ["stop" W] {"answer" W ("yes" | "no")}
replay NAME
tear NAME W         cut W bytes off the end of a log
alter NAME W T T    change a record of a log
show log NAME [NAME] | show table NAME | show messages NAME NAME [W] | show state NAME
show file T | show tool NAME
forget NAME         drop what is held in memory of a run
totals

NAMES = NAME {"," NAME}
PARAM = NAME ":" ("int" | "float" | "str" | "bool" | "list" | "object" | "any") ["=" E]
LIMIT = ("steps" | "tokens" | "time") W
STEP  = "step" NAME ["each" NAME "in" E ["lanes" W]] ":" ACTION {OPTION} ";"
ACTION = "set" E | "call" NAME E | "ask" E ["continue" NAME] | "run" NAME E
OPTION = "after" NAMES | "when" E | "retry" W ["backoff" W] ["factor" W] ["max" W]
       | "timeout" W | "error" E | "agent" NAME
```

`W` is a whole, `T` a text or block, `E` an expression (section 5). A setting
or option that may only come once and comes again is `syntax` at its first
word; `allow`, `deny` and `when` in a model may repeat. So is a limit named
twice. `timeout` fits `call` and `ask` only, `retry` and `agent` do not fit
`set`; elsewhere they are `syntax` at that word. In a `plan`, a word that is
neither `step` nor `return` is `syntax`.

| Setting | Default | At least | | Setting | Default | At least |
| --- | ---: | ---: | --- | --- | ---: | ---: |
| `latency` of a model | 100 | 0 | | `summary` | 5 | 0 |
| `rate` | 2 | 0 | | `clip` | 2000 | 16 |
| `chunk` | 16 | 1 | | `turns` | 8 | 1 |
| `seed` | 1 | 0 | | `parallel` | 4 | 1 |
| `overload` | 0 | 0 | | `lanes` | 1000000 | 1 |
| `latency` of a tool | 5 | 0 | | `retry` | 0 | 0 |
| `fail` | 0 | 0 | | `backoff` | 100 | 0 |
| `memory` | 2000 | 1 | | `factor` | 2 | 1 |
| `keep` | 4 | 1 | | `max` | 10000 | 0 |

Limits and `timeout` are at least 1, and there is none unless it is given.
`stop` is at least 1, `after` in an answer is at least 0 and 0 unless given.
All of these are at most 1000000. A number outside is `range WORD`, where
`WORD` is the word before the number.

A tool's `error` is `unavailable`, its `about` empty and its `result` null
unless given; its schema is then `{"type":"object"}`.

### Checks of Definitions

In this order, and the first that fails is the message. Models, tools, agents
and plans have separate names. A thing must be defined before its use, but a
plan may name itself.

- **Every definition:** `duplicate NAME` if there is one of the kind with this
  name (the built-in tools count, and `delegate`). Then the ranges, in the
  order of the source, for a plan with those of its steps.
- **model:** the names in its expressions, in source order.
- **tool:** the schema has no names in scope and must be evaluated without
  error: else `expression KIND` (section 5). Then `schema PATH` (section 7).
  Then the names in `result`.
- **agent:** `missing model`, `unknown model NAME`; each of `tools`: `unknown
  tool NAME`; each of `plans`: `unknown plan NAME`; each of `approve` must be
  in `tools`: `unknown tool NAME`.
- **plan:** `unknown agent NAME`. Each parameter in order: `duplicate NAME`,
  then its default (no names in scope): `expression KIND`, and `type NAME`
  when it does not fit. Each step's name in order: `duplicate NAME` when a
  parameter or an earlier step has it. Then each step in order: its item name
  likewise (`duplicate NAME` when it is a parameter or any step); the names in
  `each`; the action's tool, plan or `continue` step: `unknown tool NAME`,
  `unknown plan NAME`, `unknown step NAME` (not an `ask` step without `each`,
  or the step itself); the names in its expression; then the options in source
  order: `unknown step NAME` for each of `after`, the names in `when` and
  `error`, `unknown agent NAME`. Then the names in `return`. Then `cycle` when
  steps wait for each other.

Checking the names of an expression walks it in source order and gives
`unknown name NAME`, `unknown function NAME` or `arguments of NAME` (a wrong
number of arguments, found before the arguments are walked).

A float parameter takes an int too, and keeps it an int. `any` takes all.

## 5. Expressions

```text
E = and {"or" and}          and = not {"and" not}        not = "not" not | compare
compare = sum [("==" | "!=" | "<" | "<=" | ">" | ">=") sum]
sum = product {("+" | "-") product}     product = unary {("*" | "/" | "%") unary}
unary = "-" unary | postfix             postfix = atom {"." NAME | "[" E "]"}
atom = whole | real | text | block | "true" | "false" | "null" | NAME | NAME "(" [E {"," E}] ")"
     | "(" E ")" | "[" [E {"," E}] "]" | "{" [KEY ":" E {"," KEY ":" E}] "}"
KEY = NAME | text
```

`and`, `or`, `not`, `true`, `false`, `null` are not names of variables. No
comma may end a list. The second of two equal keys in an object is `syntax` at
it, and so is an atom, a `not` or a sign `-` inside 50 others: what counts is
the open `(`, `[`, `{` and calls and the `not`s and signs around it.
An expression in a template counts them anew.

A text or block with `{{` is a template: it is cut at each `{{` and the next
`}}` after it. What is between must be one whole expression, and what is not
is taken as it is. The value joins the parts, each expression through `str`.
A template without the `}}`, or with a bad expression, is `syntax` at the
text's token, and so is a block or a comment within an expression in it. Its
line counts as the token's own first line. A template can stand only where an
expression can. A `T` is never one, nor is a `KEY`.

Evaluation goes from left to right and stops at the first error. Its error is
the kind `expression` with one of the details `type`, `overflow`, `divide`.

- `and`, `or`: bools; the right side is looked at only if it matters. `not`: a
  bool. `-`: an int or float.
- `+`: two numbers, two texts or two lists. `-`, `*`: two numbers. An int and
  a float give a float; the int becomes the nearest float. Ints that leave the
  range are `overflow`, and float results go through `number`.
- `/`: two ints give the floor of the quotient, others a float; `%`: two ints
  only, with the sign of the right side. A zero right side is `divide` (after
  the types are checked). The smallest int by -1 is `overflow` for `/` and 0
  for `%`.
- `==`, `!=`: any two values. An int equals a float when the nearest float to
  the int does, also inside lists and objects. `<` and the like: two numbers
  or two texts, by bytes. An int and a float are compared as floats.
- `.name` and `[text]`: the entry of an object, and null if it is not there.
  `[int]`: the item of a list from 0, and null outside. Of null, all of them
  are null (`[E]` still evaluates `E`, of any type). Others are `type`.

| Function | Result |
| --- | --- |
| `str(x)` | a text as it is, else the canonical text |
| `json(x)` | the canonical text |
| `parse(s)` | the value of a JSON text, null when it is not one |
| `len(x)` | characters of a text, items of a list, entries of an object |
| `int(x)` | an int as it is; a float without its fraction; a text of an optional `-` and digits that fits, else null |
| `lower(s)`, `upper(s)`, `trim(s)` | `trim` takes white space off both ends |
| `contains(x, y)` | text in text, an equal item in a list, a key (a text) in an object |
| `starts(s, t)` | whether `s` starts with `t` |
| `replace(s, a, b)` | every `a` from left to right; an empty `a` is `type` |
| `split(s, t)` | the parts between; an empty `t` is `type` |
| `lines(s)` | the parts between `\n`, without a last one that is empty |
| `words(s)` | the longest runs without white space |
| `join(l, t)` | the items through `str`, with `t` between |
| `slice(x, a, b)` | characters or items from `a` to before `b`, both first put between 0 and the length; empty if `a >= b` |
| `first(l)`, `last(l)` | null when it is empty |
| `sum(l)` | of numbers, added from left to right like `+`, from the int 0 |
| `min(a, b)`, `max(a, b)` | two numbers or two texts; `a` when equal |
| `sort(l)` | ascending; all ints or all texts, else `type` |
| `unique(l)` | without items that equal an earlier one |
| `keys(o)` | the keys as a list |
| `get(o, k, d)` | the entry of an object, or `d` when it is not there |
| `range(n)` | the ints from 0 to before `n`; `n` over 10000 is `overflow`, under 0 is empty |
| `tokens(s)` | section 2 |
| `if(c, a, b)` | `a` or `b`; the other is not evaluated |
| `clip(s, n)` | section 2; `n` under 0 counts as 0 |

All arguments are evaluated before any is checked, except for `if`. An
argument of another type than the table says is `type`; `a`, `b` in `slice`
and `n` are ints.

`eval` has no names in scope. A failed evaluation gives the message
`expression KIND`.

## 6. Paths, Patterns and Permissions

A path is relative to the workspace, with `/` between names. It is
**normalized**: empty names and `.` are dropped, and `..` drops the name
before it. It is bad when it is empty, starts with `/`, holds a byte below 32
or a `\`, or when a `..` has nothing to drop. A path with no names left is
`.`, the workspace itself. The workspace holds no links.

In a pattern `**` stands for any bytes, `*` for any bytes but `/`, `?` for one
byte but `/`, and each other byte for itself. `***` is `**` and `*`. The whole
path must match.

An agent's `allow` and `deny` lines are rules in source order. The first that
has the kind and matches decides; without one the answer is no. A path of
`read` or `write` is normalized first; for `table` it is the key. A **demand**
is a kind and a path, and an activity may do it if its agent allows it and,
when its run was started by an activity of another run, that one may too, and
so on up.

## 7. Schemas

A schema is an object. `type` must be there, one of `object`, `array`,
`string`, `integer`, `number`, `boolean`, `any`. The others are optional and
fit only the types shown. `description` is a text and fits all.

| Keyword | Type | Meaning |
| --- | --- | --- |
| `default` | all | the value of a property that is missing |
| `enum` | all | a list of the allowed values, by `==` |
| `minimum`, `maximum` | `integer`, `number` | an int or float |
| `minLength`, `maxLength` | `string` | in characters, an int from 0 |
| `minItems`, `maxItems` | `array` | an int from 0 |
| `items` | `array` | the schema of each item |
| `properties` | `object` | an object of schemas |
| `required` | `object` | a list of texts |
| `additionalProperties` | `object` | a bool: false refuses keys that are not in `properties` |

**Reading** a schema at a path (`$` for the whole): the message is `schema
PATH` for the first fault. It is not an object, or `type` is missing or wrong:
the schema's own path. Then its keywords in key order, each with the path
`PATH.keyword`: it is not in the table or does not fit the type, or its value
is wrong. `items` is read at `PATH.items` and a property at
`PATH.properties.NAME`. A schema inside 16 others is a fault at its own path.
A default is not checked.

**Checking** a value at a path gives the first problem as `PATH: TEXT`, or the
value with defaults filled in. In this order: `expected TYPE` (`integer` takes
an int, `number` an int or float); `not a choice`; `less than N`, `more than
N`; `shorter than N`, `longer than N`; `fewer than N items`, `more than N
items`; then the items from the first, at `PATH[i]`. For an object: each of
`required` in its order at `PATH.NAME`: `missing`; then the value's keys in
order at `PATH.NAME`: checked by its schema, or `unknown` when refused; then
each property that is missing and has a `default` gets it, unchecked. `N` is
the canonical text of the number.

## 8. Tools

A call has an object of arguments. Its result is a value, or an error of a
kind and a detail. It has a cost in milliseconds. A division in a cost is
rounded down. An error costs the first number only.

A file is missing when nothing or a folder has its path. Reading a file that
is not UTF-8 is `not_text PATH`. Paths in results and errors are normalized.
A path that is bad is `path` with the path as it was given as its detail.
Lines of a text are the parts between `\n`, without a last one that is empty.

| Tool | Arguments (`?` has a default) | Demands | Cost |
| --- | --- | --- | --- |
| `read_file` | `path`, `start?`, `lines?` | read `path` | 2 + bytes of the file / 1024 |
| `write_file` | `path`, `text`, `mode?` | write `path` | 3 + bytes of `text` / 1024 |
| `list_files` | `path?`, `match?` | | 2 + files given / 16 |
| `search` | `pattern`, `path?`, `match?`, `ignore_case?`, `limit?` | | 5 + bytes searched / 4096 |
| `apply_patch` | `patch` | write each path | 4 + 2 times the hunks |
| `calc` | `expression`, `vars?` | | 1 |
| `table_get` | `key` | table `key` | 1 |
| `table_set` | `key`, `value` | table `key` | 1 |
| `table_add` | `key`, `by?` | table `key` | 1 |
| `table_delete` | `key` | table `key` | 1 |
| `table_scan` | `prefix?`, `limit?` | | 1 |
| `delegate` | `plan`, `args?` | the plan, see section 11 | none |

- **read_file** gives `{"lines", "path", "text", "total"}`: the lines from
  number `start` (from 1), at most `lines` of them, as they are with their
  `\n`, how many they are, and how many the file has. `not_found PATH`.
- **write_file** with the mode `replace` makes or replaces a file, `append`
  makes it or adds to it, `create` makes it and is `exists PATH` if something
  has the path. Missing folders are made. `not_a_file PATH` when the path is a
  folder or a file stands where a folder must be; with `create`, `exists` is
  looked at first. It gives `{"bytes", "path"}`, the bytes of `text`.
- **list_files** gives `{"count", "files"}`: the paths of all files in the
  folder and those below that match `match` and that the caller may read, in
  ascending order by bytes. A `path` that is a file gives that file. Nothing
  there is `not_found PATH`.
- **search** looks in the files that `list_files` would give, in that order,
  for lines that contain `pattern`, with ASCII letters taken as equal in both
  cases if `ignore_case`. Files that are not UTF-8 are passed over, and their
  bytes do not count. It gives `{"count", "files", "hits"}`: the number of
  lines, the paths with one, and the first `limit` as `{"line", "path",
  "text"}` with the text clipped to 160.
- **table_get** gives `{"found", "value"}`, **table_set** `{"old"}` (null when
  new), **table_delete** `{"found"}`. **table_add** adds to an int, or to 0
  when there is none, and gives `{"value"}`; another value is `type KEY`, and
  a sum out of range `overflow KEY`. **table_scan** gives `{"count",
  "entries"}` for the keys with the prefix that the caller may use: how many,
  and the first `limit` in order as `[key, value]`. Each run of section 9 that
  was started by a statement has one table, empty at first.

The arguments are checked by these schemas, all with
`"additionalProperties":false` and `"type":"object"` and with every argument
that has no default in `required`, in the order of the table: texts are
`string`, `path` of `list_files` and `search` defaults to `"."`, `match` to
`"**"`, `prefix` to `""`, `mode` has the `enum` `["create","replace","append"]`
and the default `"replace"`; `start` is an integer from 1, default 1; `lines`
from 1 to 2000, default 2000; `limit` from 1 to 1000, default 100; `pattern`
has `minLength` 1; `ignore_case` is a boolean, default false; `by` an integer,
default 1; `vars` and `args` objects, default `{}`; `value` is `any`. `show
tool` prints the schema with these keywords only.

A **scripted tool** counts its calls in a run (of a statement), from 1. The
first `fail` calls give its `error` with the detail `call N`. Later ones give
its `result`, with the names `args` and `calls`, that count, in scope. A
failed evaluation is the error `expression` with its detail. It costs its
`latency` either way.

### The Calculator

```text
sum = product {("+" | "-") product}     product = factor {("*" | "/" | "%") factor}
factor = "-" factor | power             power = atom ["^" factor]
atom = number | NAME | NAME "(" sum {"," sum} ")" | "(" sum ")"
```

A number is digits with an optional point and digits. White space may stand
between tokens. All is done in 64-bit floats as the text is read, from left to
right, and the first fault found is the error `calc`:

- `syntax at N`: the byte offset where the first token that does not fit
  starts, or the length at the end of the text. In `1.x` it is 2.
- `depth`: a factor or atom that starts while 50 others are open, before
  anything else of it is looked at.
- `unknown NAME`: a variable that is not in `vars`, or is not a number there;
  a function that is none of `sqrt`, `abs`, `floor`, `ceil`, `round` (one
  argument), `min`, `max` (one or more). For a function it is found at the
  `(`.
- `arguments of NAME`: found after the `)`.
- `exponent`: the right side of `^` is not whole or is outside -64 to 64.
  Otherwise the power starts from 1.0 and is multiplied by the left side that
  many times; for a negative one it is then 1.0 divided by it.
- `number`: the final result fails in `number(x)`.

`a % b` is `a - floor(a / b) * b`, `round(x)` is `floor(x + 0.5)` and `ceil(x)`
is `0.0 - floor(-x)`; `floor` never gives a negative zero. `min` and
`max` take the next argument when it is less, or more, than the best so far.
Dividing by zero gives an infinity or no number and goes on. The result is
`{"value"}`, a float.

### Patches

A patch is one or more files, each `--- OLD`, `+++ NEW` and one or more hunks.
A name is all after the 4 bytes; `/dev/null` means no file; else a leading
`a/` of `OLD` and `b/` of `NEW` is taken off. A hunk is a line `@@ -A[,B]
+C[,D] @@` with anything after it, `B` and `D` being 1 when left out, and then
lines that start with a space (in both), `-` (old only) or `+` (new only), until
there are `B` old and `D` new ones. A line that starts with `\` is skipped after
each line of a hunk: its `@@` line, the others and also its last. The four
numbers have at most 9 digits.

Reading it gives the error `patch` with `line N`, counted from 1, at the first
line that does not fit: also a line that would be one too many, `B` and `D`
both 0, `OLD` and `NEW` that are both `/dev/null` or two different names, or a
name for a second time (after normalizing) (all at the `+++` line), and one
after the last if the patch ends early. An empty patch is `line 1`. A bad path
is the error `path` with the name, found where the `+++` line is read, before
the second-time check. This happens before the demands are checked.

Then each file in order: `OLD` is `/dev/null`: something has the path:
`exists PATH`, or no file can be made there: `not_a_file PATH` as for
`write_file`; it starts without lines. Else it is read as for `read_file`.
The old lines of hunk `K` (from 1) are searched near the line `A - 1` (or `A`
if `B` is 0) plus the drift, which starts at 0: at distance 0, 1, 2, up to
100, each time before and then after. The place must not be before the end of
the hunk before it, and all old lines must be equal to the file's there. If
none is: the error `conflict` with `PATH hunk K`. The drift grows by the place
minus the expected line. A deleted file must have no lines left: else
`conflict` with `PATH`. New text ends with `\n` after each line, but if a file
that was read did not end so, its last line does not either (an empty file
counts as one that did). A file that ends
up without lines is empty.

When all are worked out they are written or deleted in order, with folders
made as by `write_file`. The result is `{"files", "moved"}`: for
each `{"added", "path", "removed"}`, counts of lines, and the sum of the
distances.

## 9. Runs and the Log

`run` starts a plan with an object of arguments (evaluated without names; an
error is `expression KIND`, not an object `expression type`). In this order:
`unknown plan NAME`, the evaluation, `duplicate run NAME` if a run had that
name before, then the ranges, then the arguments (section 11): `arguments
DETAIL`. An `answer` rule for `all` fits every tool; else it names a tool,
which is not checked. Ranges come before all of these for `resume`.

The run writes `<dir>/logs/NAME.log`, one record a line: `crc` of the JSON
text, a space, the JSON in canonical text, `\n`. Every record has the entries
`n`, its number from 0, `t`, the virtual time, `e`, its kind, and `r`, the
run's id. A record is in the operating system's hands before the next action.

| `e` | Further entries |
| --- | --- |
| `start` | `plan`, `args` (with defaults), `agent`; for the first also `seed` and `answers`, a list of `[TOOL, yes, after]` |
| `tool` | `step`, `tool`, `args`, `attempt`, `cost`, `ok`; `out` if ok, else `error`, `detail` |
| `model` | `step`, `turn`, `attempt`, `prompt`, `completion`, `cost`, `ok`; `reply` if ok, else `error`, `detail` |
| `refuse` | `step`, `tool`, `error`, `detail` |
| `ask` | `step`, `id`, `tool`, `args` |
| `answer` | `id`, `yes`, `by`: `rule` or `person` |
| `retry` | `step`, `attempt`, `wait` |
| `compact` | `step`, `dropped`, `before`, `after` |
| `step` | `step`, `status`, and `crc` of the canonical text of the step's value |
| `end` | `status`; `result` if `done`, else `error`, `detail`, `step` |

**Reading a log** takes lines while each is whole, has the right `crc`, and is
JSON with the right `n`. The rest is dropped.

**Replay** runs the plan again by the rules of section 11, but takes what a
`tool` or `model` record says instead of doing it: `ok`, `out` or `error` and
`detail`, `cost`, and for a model `reply` and `completion`. A `timeout` is
not looked at again. The built-in tools `table_...` are done again, once their
record was looked at like the others. The count of calls of a tool or model
moves only after the run was not stopped before it and its record was looked at.
The JSON text of each record that the run would write must be equal, byte for
byte, to that of the next one of the log. If it is not, the run ends as
`diverged` at that record, and also when a tool or model is about to be done but
it is of another kind or does not have the entries of section 9 with their types
(`cost` and `completion` from 0 to 1000000000). In a replay the seed and the
answer rules come from the first record.

When a run with `stop N` is about to do a tool or model or write a record and
`N` records are there, it ends as `stopped`, before that. That is so too when
it needs the answer of a person and has one in the log. `replay` reads the log
and stops in this way when its records are used up. It changes no file.
`resume` reads the log, cuts off what was dropped, replays, and when the
records are used up goes on for real and adds to the log. With `stop N` it
stops at `N` records in all, also inside the log. An empty log, or a first
record that is not a `start` of a plan that is defined, with `args` that fit
it and with a `seed` and `answers` in their ranges, is the message `empty log
NAME`.

After `run`, `resume` and `replay` the output is

```text
NAME STATUS time=T steps=S tokens=K records=N state=H
```

with the time, the use of the first run, the number of records the run has
gone through, and `fnv` of the state text (section 13). For `resume` and
`replay` there is a line before it: `log NAME records=N dropped=B`, the good
records and the bytes after them. After it comes, by status:

- `done`: `  result TEXT`, canonical.
- `failed`: `  error KIND STEP: DETAIL`.
- `waiting`: for each approval that waits, by id, `  approve ID TOOL ARGS`.
- `stopped`: nothing. `diverged`: `  record N`.

## 10. The Model

A conversation is a list of messages. A message has a role (`system`, `user`,
`assistant`, `tool`, `summary`), a name (the tool's, else empty), a text and
`ok`, true but for errors of tools. It costs `4 + tokens(text)`.

A model counts its attempts in a run (of a statement), from 1. That count is
`calls`. An attempt first moves the count. If `overload` is over 0 and divides
it, the attempt is the error `overloaded` with `call N`, and costs `latency`.
Otherwise the rules are tried in order: the first whose `when` is true gives
the reply through `str`; else `otherwise`; else the reply is empty. In scope
are `last`, the last message as `{"name", "ok", "role", "text"}`, `prompt`,
the text that this `ask` began with, `turn` and `calls`. A failed evaluation,
or a `when` that is no bool (`type`), is the error `expression` with its
detail and costs `latency`. A reply costs `latency + completion * rate`, where
`completion` is `tokens(reply)`. For an error `completion` is 0.

**The stream.** The reply arrives in pieces. A generator starts with the state
`(seed * 7919 + calls) mod 2147483646 + 1`; each piece has
`1 + next() mod chunk` bytes, or what is left. Pieces may cut a character. The
number of pieces adds up in the run's `chunks`.

**Calls in a reply** are found in the bytes as they arrive:

- `<call ` starts a call. All other bytes outside calls are text.
- Its head must go on with `name="X"`, then optionally ` id="Y"`, then `>`.
  `X` and `Y` are 1 to 64 bytes, none of them `"`, `<`, `>` or `\n`. If a byte
  does not fit, the call is malformed with the detail `head`.
- Then white space and a `{`; another byte is malformed: `body`. The body runs
  to the bracket that closes it: `{` and `[` open, `}` and `]` close (either
  closes either), except in texts, which run from `"` to the next `"` that no
  `\` escapes.
- Then white space and `</call>`; a byte that does not fit is malformed:
  `tail`.
- After `head`, `body` or `tail`, everything up to and with the next
  `</call>`, searched from the byte that did not fit, belongs to the call.
- The body must be JSON: else malformed with `json at N`.
- A reply that ends inside a call makes it malformed: `unclosed`, unless it
  is so already, and then nothing is added.

The answer's text is the text outside calls, with white space taken off both
ends.

**Compaction.** Before each attempt, if the messages cost more than the
agent's `memory`: let `h` be 1 if the first is `system`, else 0, and `e` the
number of messages minus `keep`; while `e > h` and message `e` (from 0) is a
`tool` one, `e` goes down by 1. If `e - h` is at least 2, the messages from
`h` to before `e` are replaced by one `summary`, and there is a `compact`
record with `e - h` and the cost before and after.

The summary is `Summary of K messages:` and then for each chosen sentence
`\n- ` and the sentence. `K` counts the replaced messages, a `summary` among
them with its own `K`. The candidates, in order, come from the replaced
messages: the lines of a text after white space is taken off, for a `summary`
all but the first and without their `- `, for others cut after each `.`, `!`
or `?` that a space follows; white space is taken off both ends, and those
that are empty or equal to an earlier one are left out. One over 120 bytes is
cut to the longest start of at most 120 bytes at a character boundary, before
it is compared. A word is a longest run of ASCII letters and digits, in lower
case, of 3 bytes or more. A candidate's score is 1000 times the sum over its
words of how often the word is in all candidates, divided by its number of
words plus 3, rounded down. The `summary` best are chosen (the earlier one
when equal) and written in their order.

## 11. The Engine

A run started by a statement is a tree of runs: a plan can start others. Below,
"run" is one of the tree. The tree has one clock, one table, one queue, one
log, one generator for retries (its first state is `seed mod 2147483646 + 1`),
one row of approval ids from 1, and the counts of its tools and models.

Each run has an id, `0` for the first and `ID.k` for the `k`-th child of run
`ID`, a status (`running`, `done`, `failed`, `cancelled`), its use of steps
and tokens, which adds the use of its children as it happens, and the time it
started. Its steps are `waiting`, `open`, `done`, `recovered`, `skipped` or
`failed`; the middle three are **settled**. A step waits for those named in
`after`, in `continue` and in its expressions. The value of a step is null
unless it is `done` or `recovered`. In scope are the parameters, the steps
and, in the action and `error` of a step with `each`, the item and `index`,
its number from 0. (`index` is then a known name and hides others.)

An **activity** is the work for one item of a step, or for the step when there
is no `each`. The queue holds pairs of a time and an activity. The earliest
time comes first, and of equal times the one that was put in first.

Following these rules in order gives one order of records. "Record" writes one.
What a rule names before it writes a record has happened when the record is
written, or when the run stops instead of that. What it names after has not.

**Main loop.** `begin` the first run. While it is running: take the next entry
of the queue whose activity is alive (its run is running and it has not
ended); entries of others are dropped and do not move the clock. Set the clock
to its time and `wake` the activity. If the queue is empty, only approvals are
left: a replay takes the next record, which must be an `answer` by `person`
for an id that waits, or the run is `diverged`; at the end of the log
`resume` takes its next given answer whose id waits and skips others. Then
`decide` with `person`. When there is no answer the run ends as `waiting`.

- **begin**(plan, args, parent activity): make the run, which starts now;
  record `start`; `advance` it.
- **advance**(run): if it is being advanced already, do nothing: the outer one
  goes on. Repeat until a pass changes nothing or the run is not running: for
  each step in source order, if it is waiting and what it waits for is
  settled, `open` it; then, while it is open and has items not begun, fewer
  than `parallel` activities of the run and fewer than `lanes` of the step
  have begun and not ended, and the run is running, `start` the next item. If
  the run is still running and all steps are settled, evaluate `return`: `end`
  as `done` with it, or as `failed` with the error, whose step is `return`.
- **open**(step): evaluate `when`; an error or a value that is no bool
  (`type`) fails the step: it becomes `failed`, and the run `end`s with the
  error `expression`. If it is false the step is `skipped`: record `step`.
  Otherwise the step is `open`. With `each`, its value must be a list, and an
  error or another type (`type`) fails it the same way; an empty one makes it
  `done` with `[]`: record `step`. `error` is not used for these.
- **start**(activity): it begins. Evaluate the action's expression; an error is
  `fail`. `set`: `finish` with the value. `call`: not an object is `fail`
  with `expression`, `type`; else `request` the tool. `run`: the same, else
  `child`. `ask`: the messages are `system` if that is not empty, or for
  `continue` a copy of that step's messages as they are, and then `user` with
  `str` of the value. Then `turn`. A `continue` of a step that was skipped, or
  `recovered` before it had messages, starts as if there was no `continue`.
- **request**(activity, tool, args): the first problem of: `denied` with `tool
  NAME`, when it is not among the agent's `tools`; `arguments` with the
  schema's problem; for `apply_patch` the errors of reading; the demands in
  order: `path`, then `denied` with `KIND PATH`; for `delegate` a plan that is
  not among the agent's `plans`: `denied` with `plan NAME`. A problem:
  record `refuse`, then `settle` with it. From here the args have their
  defaults. If the tool is in `approve`: it gets the next id, record `ask`,
  and if a rule of the run fits, the first one's answer comes after its time:
  put the activity in the queue; otherwise it waits for a person. Not in
  `approve`: `execute`.
- **decide**(activity, yes, by): record `answer`. If yes, `execute`; else
  `settle` with the error `refused` and the tool's name.
- **execute**(activity): `delegate` is `child` with its `plan` and `args`.
  Else check the `budget` with 0 tokens. Add 1 to the attempts (a call of a
  model is always attempt 1) and `use` 1 step. Do the tool. If there is a
  `timeout` under its cost, the result is the error `timeout` with `N ms` and
  the cost is `N`; what the tool did stays done. (The time limit of an `ask`
  step is for its model, not for the tools it calls.) Record `tool`. Put the
  activity in the queue at now plus the cost.
- **settle**(activity, result) of a request or child: for an `ask`, add a
  `tool` message, with the canonical text of the value or of `{"detail",
  "error"}`, clipped to the agent's `clip`, and go on with `next`. Else if it
  is ok, `finish`. Else `retry or fail`.
- **retry or fail**: if the error is `unavailable`, `timeout` or `overloaded`
  and the attempts are at most `retry`: the wait is `backoff * factor ^
  (attempts - 1)`, at most `max`, plus `next() mod (wait / 4 + 1)` (rounded
  down; the generator is used each time); record `retry`; put the activity in
  the queue after the wait. Else `fail`.
- **child**(activity, plan, args): a run inside 3 others cannot have one: the
  error `depth` with `3`. The arguments: each parameter in order: `missing
  NAME` without a default, `type NAME`; then keys that are no parameters, in
  order: `unknown NAME`; the error is `arguments` with this. An error is
  `settle`. Else add 1 to the attempts and `begin` it. Its agent is the
  plan's.
- **turn**(activity): add 1 to its turns. If they are over the agent's
  `turns`: `fail` with `turns` and that number. Set the attempts to 0; `speak`.
- **speak**: compact if needed. The prompt is the cost of all messages. Check
  the `budget` with it. Add 1 to the attempts and `use` 1 step. Do the model,
  with the `timeout` as for a tool. `use` the prompt and the completion as
  tokens. Record `model`. Put the activity in the queue at now plus the cost.
- **hear**(activity, result): an error is `retry or fail`. Else read the
  stream, and add the reply as an `assistant` message. If it has no calls,
  `finish` with `{"calls", "text", "turns"}`, where `calls` counts all calls
  in the replies of the activity. Else they are its pending calls: `next`.
- **next**: with no pending call left, `turn`. Else take the first. A
  malformed one: record `refuse` with the tool `?` and the error `malformed`,
  and `settle` with it. Else `request` it.
- **wake**(activity) goes on with what it waited for: the result of a tool
  (`settle`) or a model (`hear`), an answer (`decide` by `rule`), or after a
  wait to retry `execute`, `speak` or `child` again.
- **budget**(activity, tokens): for its run and then each run above it: steps
  used at least the limit: `steps`; tokens used plus these over the limit:
  `tokens`; time since it started at least the limit: `time`. The first that
  is found makes that run `end` as `failed` with the error `budget` and that
  word, and the step of that run that this activity is in or under, which
  becomes `failed`. The activity goes no further.
- **use** adds to the run and to each above it.
- **finish**(activity, value): it has ended. When all items of the step have,
  the step is `done`, or `recovered` if one was; its value is the value, or
  the list of them in item order: record `step`. Then `advance` the run.
- **fail**(activity, error): if the step has `error`, evaluate it with
  `error`, `{"detail", "kind"}`, in scope too (it hides others): the item is
  recovered: `finish` with the value; a failed evaluation is the error
  `expression` instead. Without it, the step is `failed` and the run `end`s
  with the error and the step's name.
- **end**(run, status): set it, with the result or error. All runs under it
  that are running become `cancelled`. Record `end`. A run with a parent
  activity: `settle` that one with the value, or with the kind and detail of
  the error, if it is alive.

`error` in a step's expressions is known only in its `error` option.

## 12. The Other Statements

- `file` and `remove` do not look at permissions. A bad path is the message
  `path PATH`; `not_found PATH`, `not_a_file PATH` as in section 8.
- `tear`: `unknown run NAME` when there was no such run; more bytes than the
  file has leave it empty.
- `alter NAME N OLD NEW`: `unknown run`, then `record N` when the log has no
  good record of that number, or it does not contain `OLD`, or `OLD` is empty.
  Changes the first `OLD` in the JSON text of the record and its `crc`, and
  leaves what the log held after the good records.
- `show log NAME [KIND]` prints the JSON of the good records, one a line, or
  those with that `e`. `show table` prints `KEY VALUE` lines (the key as it
  is, the value canonical). `show messages NAME STEP [ITEM]` prints the
  messages of an `ask` step of the first run, item 0 unless given: `[ROLE]`,
  or `[ROLE NAME]` when there is a name, or `[ROLE NAME error]` when not ok, a
  space, and the text in canonical (JSON) form; `unknown step NAME` when there
  are none. `show state` prints the state text. `show file` prints
  `file PATH bytes=N crc=C` and then the lines of the text, each after two
  spaces; `not_found`, `not_text`, `path` as above. `show tool` prints the
  schema: `unknown tool NAME`.
- `show table`, `messages`, `state` and `forget` need the run in memory, and
  give `unknown run NAME` after `forget`. `resume` and `replay` put it back.
  All of `resume`, `replay`, `tear`, `alter`, `show log` work from the file.
- `totals` prints `runs=R records=N tools=T models=M chunks=C tokens=K`: the
  statements `run`, `resume` and `replay` that got to a status line, and the
  sums over them of the records, the tools that were done (not taken from a
  log), the models likewise, the `chunks`, and the tokens of the first run.

If a file operation fails for another reason than those named, the program
prints `error: io` and exits with 1.

## 13. State Text

Lines that each end with `\n`:

```text
clock T records N chunks C approvals A generator G
run ID PLAN STATUS steps S tokens K            for each run, in the order they began
step NAME STATUS VALUE                         after its run, in source order; the value is canonical
messages NAME ITEM COUNT TOKENS H              after its step, for each item that has messages
tool NAME CALLS                                for scripted tools that were called, by name
model NAME CALLS                               for models that were called, by name
table KEY VALUE                                by key
```

`A` is the last approval id, `G` the generator's state, `TOKENS` the cost of
the messages, and `H` is `fnv` of `ROLE`, `\n`, `NAME`, `\n`, `TEXT`, `\n` of
all of them, one after the other. `KEY` in a `table` line is in canonical text.

## 14. The Benchmark

A generator with the state 29 at first gives the numbers; "pick(l)" is
`l[next() mod length]`. `WORDS` is

```text
amber basin cedar delta ember fjord grove harbor island jungle kernel lagoon meadow nectar orchid pepper quartz river
saddle timber umbra valley willow yarrow zephyr anchor beacon copper dune engine falcon garnet hollow indigo
```

**Files**, written before the script, in this order. `docs/note-NN.md` for
`NN` from `00` to `23`: `20 + next() mod 30` lines. A line is `5 + next() mod
8` words, each `pick(WORDS)`, joined by spaces; if the last number was even
`.` follows, else ` total` and a space and `next() mod 1000`. `docs/private.md`:
the line `nobody reads the amber file`. `docs/plan.md`: twelve lines
`N. visit the ` and `pick(WORDS)`, a space, and `pick(WORDS)`, `N` from 1.
`src/part-N.txt` for `N` from 0 to 11: 60 lines `let `, `pick(WORDS)`, `_`,
the line's number from 1, ` = `, `next() mod 10000`. Each line ends with `\n`.

**The script** starts with these definitions:

```text
model reader {
  latency 300ms; rate 3ms; chunk 24; seed 11; overload 13;
  when turn == 1 reply <<R
I will look for "{{last(words(prompt))}}" in the notes first.
<call name="search" id="s{{calls}}">{"pattern": {{json(last(words(prompt)))}}, "path": "docs", "limit": 6}</call>
R;
  when turn == 2 and parse(last.text) != null reply <<R
There are {{parse(last.text).count}} lines. The first two notes should do. Let me read them.
<call name="read_file" id="a">{"path": {{json(str(parse(last.text).files[0]))}}, "lines": 40}</call>
<call name="read_file" id="b">{"path": {{json(str(parse(last.text).files[1]))}}, "start": 11, "lines": 40}</call>
<call name="calc">{"expression": "sqrt(n) * 2.5 + n / 7 - n % 3", "vars": {"n": {{json(parse(last.text).count)}} }}</call>
R;
  when turn == 3 reply <<R
The weight is {{last.text}}. I keep it with the topic.
<call name="table_set">{"key": {{json("weight/" + last(words(prompt)))}}, "value": {{json(last.text)}} }</call>
<call name="table_add">{"key": "asked"}</call>
<call name="read_file">{"path": "docs/plan.md"}</call>
R;
  when turn == 4 reply <<R
One more look at the whole table, and a call that the rules refuse.
<call name="table_scan">{"prefix": "weight/"}</call>
<call name="write_file">{"path": "docs/plan.md", "text": "mine now"}</call>
<call name="calc" {"expression": "1"}</call>
R;
  otherwise reply "Here is what I found about {{last(words(prompt))}} after {{turn}} turns. The last answer was {{clip(last.text, 60)}}";
};
model planner {
  latency 450ms; rate 4ms; chunk 40; seed 5;
  when turn == 1 reply <<R
Two helpers can share this.
{{join(split(prompt, ","), " and ")}} are the topics.
<call name="delegate" id="one">{"plan": "find", "args": {"topic": {{json(trim(split(prompt, ",")[0]))}} }}</call>
<call name="delegate" id="two">{"plan": "survey", "args": {"topics": {{json(split(prompt, ","))}}, "limit": 4}}</call>
<call name="delegate" id="three">{"plan": "secret", "args": {}}</call>
R;
  when turn == 2 reply "<call name=\"table_get\">{\"key\": \"asked\"}</call>";
  otherwise reply "The helpers are done. They asked {{str(parse(last.text).value)}} times.";
};
tool weather {
  about "A service that fails at first"; latency 80ms; fail 2; error unavailable;
  schema {type: "object", properties: {city: {type: "string", minLength: 2}, days: {type: "integer", minimum: 1, maximum: 14, default: 3}}, required: ["city"], additionalProperties: false};
  result {city: args.city, high: range(args.days), text: "Day {{calls}} in {{upper(args.city)}}", mean: (len(args.city) * 7 + calls) / 4.0};
};
tool slow_index { latency 900ms; result {rows: calls * 100}; };
agent librarian {
  model reader; system "You answer from the notes in docs. Quote little. Keep what you learn in the table.";
  tools search, read_file, list_files, calc, table_set, table_add, table_get, table_scan, write_file, weather, slow_index;
  deny read "docs/private*"; allow read "docs/**"; allow read "out/*.md"; allow write "out/**"; allow table "**";
  memory 1100; keep 5; summary 6; clip 1800; turns 7;
};
agent coder {
  model reader; tools read_file, write_file, apply_patch, search, calc, table_add; approve apply_patch;
  allow read "src/**"; allow write "src/*"; allow write "out/*.log"; allow table "edits";
};
plan find(topic: str) agent librarian budget tokens 30000, time 5m {
  step answer: ask "Tell me what the notes say about {{topic}}" retry 2 backoff 150ms;
  step weight: call table_get {key: "weight/" + topic} after answer;
  return {topic: topic, answer: answer.text, turns: answer.turns, weight: weight.value};
};
plan survey(topics: list, limit: int = 3) agent librarian parallel 3 budget steps 90 {
  step scan each topic in topics lanes 2: call search {pattern: str(topic), path: "docs", ignore_case: true, limit: limit} retry 1 timeout 100ms;
  step first_files each found in scan: set found.files[(index * 7 + limit) % max(len(found.files), 1)];
  step read each file in sort(unique(first_files)): call read_file {path: file, start: 1 + index * 3, lines: 25} error {text: "", lines: 0, total: 0};
  step score each part in read: call calc {expression: "(lines * 1.5 + words) / max(total, 1) ^ 2", vars: {lines: part.lines, total: part.total, words: len(words(part.text))}};
  step city: call weather {city: "Lagos", days: limit} retry 3 backoff 90ms factor 3 max 200ms;
  step index: call slow_index {} timeout 700ms retry 1 error {rows: 0 - 1, why: error.kind};
  step report: call write_file {path: "out/survey.md", text: <<T
# Survey of {{join(topics, ", ")}}

{{join(split(json(score), "},"), "\n")}}
{{city.text}} with {{index.rows}} rows.
{{clip(join(read, "\n"), 700)}}
T
  } when len(score) > 0 after index;
  step back: call list_files {path: "out", match: "**.md"} after report error {count: 0};
  return {files: len(read), scores: score, city: city.mean, bytes: report.bytes, listed: back.count, hits: sum([0, scan[0].count])};
};
plan edit(file: str, line: int, slip: int = 0) agent coder {
  step old: call read_file {path: "src/{{file}}", start: line, lines: 3};
  step patch: call apply_patch {patch: <<P
--- a/src/{{file}}
+++ b/src/{{file}}
@@ -{{line + slip}},3 +{{line + slip}},4 @@ near
 {{lines(old.text)[0]}}
-{{lines(old.text)[1]}}
+{{lines(old.text)[1]}} + {{line}}
+# touched at {{line}}
 {{lines(old.text)[2]}}
P
  } error {moved: 0 - 1, files: [], why: error.kind + " " + error.detail};
  step again: call search {pattern: "touched at", path: "src"} after patch;
  step log: call write_file {path: "out/edits.log", mode: "append", text: "{{file}} {{line}} {{json(patch)}}\n"};
  step count: call table_add {key: "edits", by: len(patch.files)};
  return {patch: patch, touched: again.count, log: log.bytes, edits: count.value};
};
agent chief {
  model planner; system "You split work between helpers.";
  tools delegate, table_get, table_scan; plans find, survey;
  allow read "docs/**"; allow write "out/survey.md"; allow table "**";
  clip 700; turns 4;
};
plan team(topics: list, file: str) agent chief parallel 2 budget steps 160, tokens 60000 {
  step found each topic in topics lanes 2: run find {topic: topic} error {topic: topic, weight: null};
  step wide: run survey {topics: topics} retry 1 backoff 50ms;
  step talk: ask join(topics, ",") after found;
  step denied: run edit {file: file, line: 4} error "{{error.kind}}: {{error.detail}}" when wide.files > 1;
  return {found: len(found), wide: wide, talk: talk.text, denied: denied};
};
```

Then, for each job `i` from 1 to `<jobs>`, `r = next()`, and by `r mod 8`
a line with a `run` of `jI` (`I` is `i`):

| `r mod 8` | Statement, without its end |
| --- | --- |
| 0, 1 | `run find {topic: "A"} as jI seed S` |
| 2, 3 | `run survey {topics: ["A", "B", "C", "D"], limit: L} as jI seed S` |
| 4, 5 | `run edit {file: "part-F.txt", line: N, slip: P} as jI seed S answer Y to apply_patch after 700` |
| 6 | the same without ` answer Y to apply_patch after 700` |
| 7 | `run team {topics: ["A", "B", "C"], file: "part-F.txt"} as jI seed S` |

The numbers are drawn in the order of the text: `A` to `D` are `pick(WORDS)`,
`L` is `2 + next() mod 4`, `S` is `next() mod 1000`, `F` is `next() mod 12`,
`N` is `1 + next() mod 57`, `P` is `next() mod 3`, and `Y` is `no` if `next()
mod 5` is 0, else `yes`. Then

1. if `i mod 5` is 2, ` stop Q` with `Q = 4 + next() mod 24` comes after the
   seed (drawn last), and after the line `resume jI;`,
2. if `r mod 8` is 6, a line `resume jI answer 1 yes;`,
3. if `i mod 4` is 1, a line `replay jI;`,
4. a line `show log jI end;` and a line `forget jI;`.

Each ends with `;` and `\n`. After the jobs come `show file "out/survey.md";`,
`show file "out/edits.log";` and `totals;`. The files are not written by the
script but as section 8 writes them.

The result line is

```text
agent_runtime jobs=J records=N tools=T models=M tokens=K logs=L checksum=H
```

with the numbers of `totals`, `L` the CRC-32 of the bytes of all logs, one
after the other in job order, as 8 hex digits, and `H` the `fnv` of all that
the script printed.
