# Script Interpreter

Interpret a small, integer-only dialect of JavaScript called DeskScript.
The benchmark evaluates a courier dispatch policy. Script mode accepts
arbitrary programs in this language. Both modes use the same evaluator.
This specification, program, examples and data are original MIT fixtures.

## Interface

- `script_interpreter script PATH` reads one ASCII source file. Print
  one line per call to `print`. An uncaught fault prints one final
  line `error CODE`. An uncaught user throw prints `throw VALUE`.
  A syntax error anywhere prints only `error syntax`. Script errors
  inside readable files are normal results with exit status zero.
- `script_interpreter N` runs the exact program in `dispatch.js`,
  embedded in the binary. Parse once per invocation. Evaluate N times,
  each time with fresh state. N is between 1 and 100000. Start with
  state 73. Before each evaluation set state to
  (state * 48271) modulo 2147483647. Bind integer constants
  `round` and `seed` to the one-based evaluation number and state.
  In script mode their initial values are 1 and 73.
- In benchmark mode capture the program's printed line of five integers.
  Sum each of the first four columns independently. Starting with checksum
  17, append each of the five integers x from left to right by setting
  checksum to (checksum * 65599 + x) modulo 1000000007. Print a single
  newline-terminated line with no other output.

      script_interpreter rounds=N fees=F tips=T minutes=M rush=R checksum=H

Ordinary implementations tokenize the source, parse an abstract syntax
tree and interpret that tree directly. Use a chain of lexical scopes
with name lookup, indexed dense arrays, insertion-ordered object properties,
heap identities for mutable objects and functions, and a stable comparison
sort. A frame or heap entry can live to the end of an evaluation. Use
64-bit signed integers. The benchmark has no platform-specific input.
No host language evaluation, source recognition or external JS engine.

## Tokens

Names start with an ASCII letter, dollar or underscore. More characters
may also be digits. A decimal integer is one or more digits. Leading
zeros are decimal. Hexadecimal literals start with 0x or 0X followed by
hex digits. Reject a numeric literal touching an identifier. Strings use
single or double quotes with escapes for n, t, r, b, f, either quote,
backslash, slash and xHH with two hex digits for an ASCII byte. No raw
line breaks. Ignore spaces, tabs, CR and LF, // comments through end of
line and non-nesting /* */ comments. Unterminated comments and bad
escapes are syntax errors.

Use the longest operator token. Keywords are let, const, function,
return, if, else, while, do, for, of, in, break, continue, switch, case,
default, throw, try, catch, finally, typeof, void, delete, true, false,
null, undefined and this. A keyword can be a property name. Other
identifiers can be variable names.

## Statements

Every expression statement, variable declaration, do-while, return,
throw, break or continue needs a final semicolon. An empty semicolon is
a statement. A block encloses statements in braces. Each block creates a
lexical scope and an empty statement does nothing. Allow these forms.

    let x;
    let x = expression;
    const x = expression;
    function name(a, b) { statements }
    if (test) statement else statement
    while (test) statement
    do statement while (test);
    for (init; test; step) statement
    for (let name of expression) statement
    for (const name in expression) statement
    switch (value) { case expression: statements default: statements }
    break;
    continue;
    return expression;
    throw expression;
    try { statements } catch (name) { statements } finally { statements }

Declarations introduce a single binding at execution time, without
hoisting. Evaluate the initializer before defining the binding. A bare
let initializes to undefined. A duplicate binding in one scope raises
`duplicate`. An unbound identifier raises `name` on read or assignment.
Assigning to a const raises `constant`. Const permits mutating its
referent. User functions have a mutable declaration binding. Native
globals are constants. A nested scope may shadow any binding.

The else is optional. The nearest unmatched if takes it. For-loop init
is empty, a declaration or an expression. Test and step are optional.
One enclosing scope holds the loop variable throughout a classical for.
A continue goes to the step or to the next condition in a while loop.
For-of and for-in accept let or const. Evaluate the iterable once,
snapshot values or keys before the loop and create a fresh binding
per turn. For-of accepts strings and arrays. For-in visits own enumerable
keys of strings, arrays and objects, as strings. Invalid iterables raise
`type`. An array or string has keys "0" through its last index.

Switch evaluates the selector once. Check cases in source order using
strict equality, stopping at the first match. Start there or at the
optional single default. Fall through subsequent statements until break.
A switch opens one scope for its cases. Continue targets a surrounding
loop. A bare return gives undefined. Misplaced control flow raises
`control` if it escapes a function or the script. A try requires a catch
or a finally or both. A catch sees the thrown value or the fault code as
a string in its scope. Finally always runs, including during return,
throw and loop control. Its abrupt completion overrides an earlier one.

## Expressions

From weakest to strongest, each row is one precedence level. Assignment
and conditional operators associate to the right, others to the left.
Evaluate operands, entries and arguments left to right. A conditional
evaluates only one branch. Logical operators short-circuit and return an
operand. Nullish selection uses the right side for null and undefined.

    = += -= *= /= %= **= &= |= ^= <<= >>=
    test ? yes : no
    ??
    ||
    &&
    |
    ^
    &
    == != === !==
    < <= > >= in
    << >>
    + -
    * / %
    **
    ! ~ + - typeof void delete ++ --
    postfix ++ --
    obj.key  obj[expr]  fn(args)

Power also associates to the right. Unary binds tighter than power.
Use integer division truncated toward zero, remainder with dividend
sign, signed bit operations and arithmetic right shift. Exponents
0..31 and shift counts 0..62 are valid. An out-of-range operand raises
`range`, a zero divisor raises `zero`. Inputs keep intermediate numeric
values and literal magnitudes below 10^15, and total allocated elements
within practical memory. No floating point or NaN. Unary plus and minus
convert to numbers. Plus concatenates string representations if either
operand is a string, otherwise it adds numbers. Relational comparisons
are lexical for two strings and numeric otherwise.

Strict equality uses equal types and values, comparing mutable values and
functions by identity. Loose equality additionally equates null and
undefined and compares mixed numbers, strings and booleans numerically.
A nonnumeric string in a mixed comparison raises `number`. Other mixed
pairs are unequal. False values are false, zero, empty string, null and
undefined. Convert null and false to zero and true to one. Convert a
string by trimming whitespace and reading signed decimal digits with
an optional leading plus or minus. Empty or whitespace-only gives zero.
Invalid string conversions raise `number`. Undefined and objects cannot
convert to numbers and raise `type`.

Primary forms include literals, identifiers, this, parentheses, function
expressions `function(a,b) { ... }`, arrays `[x, y]`, and objects
`{key: x, "key": y, 4: z, [computed]: w}`. Allow trailing commas in
arrays and objects. No holes in literals. Later duplicate keys overwrite
in place. No arrow functions, classes, new, templates or regular expressions.

Assignment evaluates a reference before its right-hand side, once.
Compound assignment reads the old value before the right-hand side.
Only names and properties are valid targets. Invalid targets are syntax
errors. Prefix increments and decrements return the new numeric value,
postfix forms return the old numeric value. Void evaluates then gives
undefined. Typeof an unbound name is "undefined". Other typeof results
are "undefined", "boolean", "number", "string", "function" or "object"
including null and arrays in the last case. Delete accepts a property
reference only. Delete an own object property, or set an existing array
slot to undefined without shrinking. Return true even if absent.
Deleting other targets raises `type`.

Functions capture the declaring environment. Each call creates a fresh
scope with mutable parameters and a this binding. Missing arguments are
undefined. Ignore extra arguments. Function bodies execute in that scope.
A function reaching the end returns undefined. A call via a property
sets this to its receiver, otherwise this is undefined. Top-level this
is undefined. A nonfunction call raises `type`. Call nesting above 48
raises `depth`. No duplicate parameters. Built-in methods are reserved
at their documented receivers and need only support direct method calls.
Function values include anonymous functions and references to declarations.

## Properties

Property keys use string conversion. Dot access accepts any name.
Ordinary objects preserve insertion order. Updating a key preserves its
position. Deleting then adding moves it to the end. Look up missing keys
along the prototype chain. Writes always create or update an own property.
A missing key yields undefined. `key in object` also checks inherited
properties. Object.create sets the prototype. Other objects have no
prototype. An array or string has a nonenumerable length. Only canonical
nonnegative decimal indices are valid indexed keys. An out-of-bounds
read gives undefined. Array writes extend with undefined values.
Setting array length truncates or extends. A length outside 0..100000,
or index write outside 0..99999, raises `range`. Other array writes
and any string writes raise `type`. Property access on other primitives
or functions raises `type`.

Print strings as themselves, integers in decimal and booleans, null and
undefined in lowercase. Objects print as [object Object], functions as
[function], and arrays join with commas, including nested arrays. Null
and undefined entries contribute empty strings to an array join. There
are no cyclic array-to-string conversions in the test domain.

## Standard Functions

Currying and rebinding native functions are outside the language.
Wrong argument counts on built-ins raise `arity`. Unsupported types
raise `type`. Optional arguments may be omitted. All other arguments
are required. All callbacks are user functions. Method lookup on objects
first checks their own and inherited properties.

- `print(...values)` joins with single spaces and appends LF. With no
  arguments print a blank line. Return undefined. `String(x)`,
  `Number(x)` and `Boolean(x)` use the conversions above. `parseInt(s,
  radix=10)` converts the trimmed string representation using an
  optional sign and digits 0..9 a..z case insensitively. Require at
  least one digit and consume all characters. Invalid input raises
  `number`. Only bases 2..36 are valid, otherwise raise `range`.
- `Math.abs(n)`, `Math.sign(n)`, `Math.pow(n, exponent)`,
  `Math.sqrt(n)` rounded down, `Math.min(...values)` and
  `Math.max(...values)` use numeric conversion. Negative square root
  raises `range`. Min and max need at least one operand.
- `Array.isArray(x)` returns a boolean. `Array.from(x)` copies an array
  or splits a string into characters. `Array.of(...values)` makes a
  new array. `Object.keys(x)`, `Object.values(x)` and `Object.entries(x)`
  return arrays in own key order. Each entry is a two-element array.
  `Object.hasOwn(x,key)` checks only own properties including length.
  These four accept string, array or object.
- `Object.create(proto)` accepts an object or null. `Object.getPrototypeOf(x)`
  returns the prototype or null for an ordinary object. `Object.assign(x,
  ...sources)` writes each source's enumerable own keys and values to
  an ordinary target object and returns it. `Object.fromEntries(pairs)`
  makes an object from an array of arrays of length two, converting keys
  to strings. `String.fromCharCode(...values)` builds ASCII text from
  numeric codes 0..127, otherwise raise `range`.

### Arrays

Integer positions use numeric conversion. For slice, splice, fill and
indexOf starts, negatives count back from the end, clamped to the range
0..length. End positions are exclusive. Omitted starts are zero and
omitted ends are length.

- push(...values), pop(), unshift(...values), shift() mutate in array
  order. Insertions return length, removals return the value or undefined.
  reverse() mutates and returns the receiver.
- join(separator=",") uses string conversion. slice(start,end) makes a
  shallow copy of a range. concat(...values) copies the receiver then
  appends each operand, spreading arrays one level. fill(value,start,end)
  mutates and returns the receiver. splice(start,count,...values) removes
  up to count entries, clamping negative counts to zero and excessive
  counts to the remaining length. Insert the values in their place.
  Return an array of removed values. The first two arguments are required.
- at(index) returns the indexed value with negatives counting from the
  end, or undefined when outside. includes(value,start) and
  indexOf(value,start) search by strict equality. Return a boolean and
  the first matching index or -1 respectively.
- map(fn), filter(fn), some(fn), every(fn), find(fn), findIndex(fn) and
  forEach(fn) visit a snapshot of elements in ascending order and call
  fn(value,index,array). Map collects results and filter keeps entries
  with truthy results. Some and every return booleans. Find returns the
  first matching value or undefined. FindIndex returns the index or -1.
  Stop when the answer is determined. ForEach returns undefined.
- reduce(fn,initial) and reduceRight(fn,initial) use a snapshot in
  forward or reverse order. Call fn(acc,value,index,array). The optional
  initial accumulator defaults to the first visited value, which is then
  skipped. Missing initial with an empty receiver raises `empty`.
- sort(fn) sorts in place and returns the receiver. Default order is
  lexical on string representations. An optional pure comparator
  fn(a,b) returns a number with negative meaning a precedes b. Preserve
  input order among equal entries. Comparator calls have no side effects.
- flat(depth=1) copies and spreads nested arrays by the given number of
  levels. Allowed depth is 0..16, otherwise raise `range`.

### Strings

ASCII only. Convert search terms, replacements and separators to strings.
Numeric positions beyond an endpoint clamp there unless specified.

- charAt(i) gives a single character, or "" when out of bounds.
  charCodeAt(i) returns its code or -1. at(i) supports negative offsets
  from the end and returns undefined out of bounds.
- slice(start,end) uses array slice rules. substring(start,end) clamps
  negatives to zero and swaps endpoints if start exceeds end.
- indexOf(needle,start), includes(needle,start) and startsWith(needle,start)
  search at or after the start, or precisely there for startsWith.
  Omitted or negative starts mean zero. endsWith(needle) checks the
  suffix. An empty needle matches at every position.
- split(separator) preserves empty parts. An empty separator produces
  characters. trim(), trimStart(), trimEnd(), toUpperCase(), toLowerCase()
  have their usual ASCII meaning. repeat(count) requires 0..100000.
  padStart(width,pad=" ") and padEnd(width,pad=" ") repeat and truncate
  pad to reach width. Width uses the same range. An empty pad does nothing.
  Invalid ranges raise `range`.
- replace(search,replacement) substitutes the first literal occurrence.
  replaceAll(search,replacement) substitutes non-overlapping occurrences
  from the left. For both, an empty search raises `range`. No dollar
  substitutions. concat(...values) appends string conversions.

### JSON

`JSON.parse(text)` accepts standard ASCII JSON arrays, objects, strings,
true, false, null and decimal integers within the arithmetic domain.
Decode standard escapes including ASCII unicode escapes. Reject invalid
input, trailing text, non-ASCII escapes, fractions, exponents and leading
zeroes with `json`. Objects retain their first key position on duplicates.

`JSON.stringify(value)` writes compact JSON in insertion order. Escape
quotes and backslash, use short escapes for backspace, tab, newline,
form feed and carriage return and lowercase four-digit unicode escapes
for other codes below 32. Leave slash unescaped. Omit undefined and
function-valued object properties. Use null for such array entries.
Top-level functions and undefined yield undefined. A reference cycle
raises `cycle`. Shared but acyclic objects are serializable.

## Collection And Property Extensions

These forms are also available to scripts. They do not change dispatch.js.

- `value?.name` and `value?.[expression]` test only the receiver of that
  property access. On null or undefined they produce undefined without
  computing the key. Each subsequent access needs its own guard.
  Otherwise read as usual. An optional access is not an assignment,
  update or delete target. Optional calls are outside this subset.
- `[...source, item]` and `f(first, ...source)` expand a for-of snapshot.
  An array literal may combine any number of ordinary and spread entries.
  So may an argument list. `{key: value, ...source}` copies enumerable
  own properties as in Object.assign, in their original order.
  Evaluate sources once in left-to-right order. Invalid sources raise
  `type`. The ellipsis is valid only in these three contexts.
- `Map()` creates an insertion-ordered key/value collection. `Map(pairs)`
  takes an array of two-element arrays as for Object.fromEntries, but
  keys retain their types. Use strict equality, including object identity.
  `Set()` creates an insertion-ordered collection of unique values.
  `Set(source)` accepts any for-of iterable. Both factories are global
  native functions. No new keyword.
- Both collections have a read-only numeric `size`. They provide
  `has(key)`, `delete(key)` returning a boolean, `clear()` returning
  undefined, and `keys()`, `values()`, `entries()` returning new arrays.
  Map entries are key/value arrays. Set keys equal values, so each entry
  is a two-element array with its value twice. An update preserves
  position. Deleting and adding again moves the key to the end.
- A map provides `get(key)` returning undefined for absence and
  `set(key,value)` returning the receiver. A set provides `add(value)`
  returning the receiver. Collection `forEach(fn)` takes a snapshot and
  calls fn(value,key,receiver) for each entry, returning undefined.
  For-of and spread yield entries for maps and values for sets.
  Array.from accepts both. For-in yields no keys.
- These collections have type "object" and distinct identity. Print
  as [object Map] or [object Set]. JSON.stringify serializes either
  as {}. No enumerable own properties. Reading any unrecognized key
  yields undefined. They reject property writes. Unsupported methods,
  noniterables or invalid pairs raise `type`. Required argument counts
  and callback rules apply as for arrays.

## Nonmutating Transforms

Use these additional library functions in scripts. Existing arity,
type, conversion and iteration rules apply.

- `numbers.toReversed()`, `numbers.toSorted(fn)` and
  `numbers.toSpliced(start,count,...values)` are array methods returning
  a shallow copy after the requested operation, leaving the receiver
  unchanged. For toSorted the comparator is optional as for sort.
  With toSpliced return the modified copy, discarding the removed elements.
- `array.with(index,value)` returns a shallow copy replacing one existing
  element. Negative indices count back from the end. An invalid index
  raises range. `array.lastIndexOf(value,start)` returns the last matching
  index at or before the optional start, defaulting to length minus one.
  Negative starts count from the end. Return -1 for no match or a
  start before the array. Use strict equality.
- `array.findLast(fn)` and `array.findLastIndex(fn)` are find and
  findIndex with reversed visitation and original indices.
  `array.flatMap(fn)` maps a snapshot and flattens just the result's
  first level. `array.groupBy(fn)` calls fn(value,index,array) on a
  snapshot and partitions values by the string representation of each
  result into an ordinary object of arrays, in encounter order.
  `Object.groupBy(source,fn)` accepts any for-of iterable. It uses
  fn(value,index) and otherwise the same grouping semantics.
- `set.union(other)`, `set.intersection(other)`, `set.difference(other)`
  and `set.symmetricDifference(other)` return new sets. Visit left keys
  in insertion order first, then right-only keys in their insertion
  order where applicable. `set.isSubsetOf(other)`,
  `set.isSupersetOf(other)` and `set.isDisjointFrom(other)` return
  booleans. These seven methods require another set or raise type.
- `number.toString(radix=10)` uses lowercase digits, a minus sign for
  negatives, and bases 2..36. `number.toFixed(places=0)` writes decimal
  text with exactly the requested fractional digits, adding a decimal
  point only if places is positive. Allow 0..20 places. Out-of-range
  radices or precisions raise range. When calling a method directly on
  a numeric literal, parenthesize the literal.
- `text.lastIndexOf(needle,start)` returns the greatest matching start
  at or before the requested position, otherwise -1. Clamp start into
  0..length, default length. `text.localeCompare(other)` converts the
  argument to a string and returns -1, 0 or 1 in ASCII order.
- For `text.replace(search,replacement)` and replaceAll, a user
  function replacement receives (matchedText,index,originalText).
  Use its string-converted return as the replacement. Search only the
  original text and invoke callbacks from left to right.

## Pattern Objects

`RegExp(pattern, flags="")` is a global factory function. Convert each
argument to a string. Accept no flags or the single flag "i" for ASCII
case-insensitive matches. Any other flags or invalid patterns raise
`pattern`. This subset has no state between searches.

- A pattern is a sequence of atoms with optional quantifiers. A single
  initial ^ requires a match at the beginning. A final $ requires the
  end. Both are optional. An empty pattern matches the empty string.
- A literal ASCII character matches itself. Dot matches any character
  except CR or LF. A bracket class such as [a-z0-9] matches one member.
  An initial ^ inside a class negates membership after case folding.
  Empty classes and reversed ranges are invalid. Use a backslash before
  a literal dash or closing bracket in a class. Only single literal
  endpoints can form a range. A range includes both endpoints.
- Backslash escapes d, w and s match digits, word characters (ASCII
  letters, digits, underscore) and whitespace (space, tab, CR, LF).
  Uppercase D, W and S mean the complement. These escapes also work in
  classes. Backslash escapes n, t and r match the respective control
  characters. Any escaped punctuation matches itself. Other escaped
  letters, escaped digits and a final backslash are invalid. The script
  scanner processes string escapes first, so write `RegExp("\\d+")`.
- Outside a class the metacharacters are ^ $ . [ ] ? * + ( ) { } |
  and backslash. Unescaped parentheses, braces, |, stray ], misplaced
  anchors and missing or repeated quantifier operands are invalid.
  No grouping, alternation or counted repetitions.
- A following ? means zero or one atom, * means zero or more, + means
  one or more. Search for the earliest start and the longest match at
  that start. Ordinary implementations use dynamic programming over
  text positions and pattern atoms. No exponential backtracking.
- Methods `test(text)`, `exec(text)` and `findAll(text)` convert the
  input to a string. Test returns a boolean. Exec returns null if no
  match. Otherwise return an ordinary object whose own keys in order
  are match (matched string), index (start) and end (exclusive).
  FindAll returns an array of nonoverlapping matched strings from left
  to right. After an empty match, advance one character from its start.
  Include an empty match at the end if applicable. Anchors always refer
  to the original text.
- Pattern objects have distinct identity, type "object" and string
  representation /pattern/flags with the original pattern and flags
  verbatim. They stringify to {} in JSON. They have no enumerable keys.
  Their read-only source and flags properties return their original
  strings. Unknown properties give undefined. Invalid calls raise the
  usual type or arity faults.
