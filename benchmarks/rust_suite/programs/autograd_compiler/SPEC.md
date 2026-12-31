# Autograd Compiler Specification

A compiler for a small tensor language. It parses and checks a program,
lowers a function to a graph, differentiates and optimizes the graph, plans
its memory and runs it. This file is the only source for each version. Two
versions that follow it print the same bytes.

All code here is written for the suite. It copies no other project.

## 1. Command Line

```text
autograd_compiler <programs> <steps> <dir>    the benchmark of section 12, then its result line
autograd_compiler script <file>               run a script (section 11)
```

A failure to read or write a file, or a script that is not UTF-8, prints `error: io`. Other arguments print
`error: usage`, also when `<programs>` is not from 0 to 100000 or `<steps>`
not from 1 to 100000. Both exit with status 1. Everything else exits with 0.

## 2. Numbers

A tensor holds `float32` values in row-major order. "f32(x)" rounds a
`float64` to the nearest `float32`.

- `add sub mul div neg` are `float32` operations.
- `exp log sqrt tanh` are f32 of the `float64` function of the value.
- `relu(x)` is `x` if `x > 0`, else 0. `abs` clears the sign.
- `max(a, b)` is `a` if `a > b`, else `b`. `min(a, b)` is `a` if `a < b`,
  else `b`. `greater(a, b)` and `equal(a, b)` are 1 or 0.

The order in which a matrix product, a reduction or a softmax adds its terms
is free, and so is a fused multiply-add there. Values are printed with few
digits for this reason.

**Fixed text**, for tensor values: `nan`, `inf` or `-inf`, else four digits
after the point, rounded to nearest on the exact value with ties to even.
`-0.0000` is written `0.0000`.

**Constant text**, for constants in a graph: the fewest digits that read back
as the same `float32` (the closest to it of those), with at least one digit
after the point. If the value is not zero and its size is below f32(0.0001) or
at least f32(1e16), it is written as digits, `e` and an exponent without a plus sign
or leading zeros, and then without a needless point: `1e-5`, `2.5e-6`, `1e16`.
Others are `NaN`, `inf`, `-inf` and `-0.0`.

**Random numbers**: `next()` is `state = state * 48271 % 2147483647` and gives
the new state.

## 3. The Language

```text
dim batch = 2, input = 3, hidden = input + 1, layers = 2;
const scale = 0.5;

fn dense(x: [batch, input], w: [input, hidden], b: [hidden]) -> [batch, hidden] {
    return relu(x @ w + b);
}

fn loss(x: [batch, input], w: [input, hidden], b: [hidden], g: [layers, hidden]) -> [] {
    var h = dense(x, w, b) * scale;
    for i in 0..layers {
        h = h * g[layers = i];
    }
    return mean(square(h));
}
```

**Tokens.** The source is bytes. Spaces, tabs, `\r` and `\n` separate tokens
and `#` starts a comment to the end of its line. A name is an ASCII letter or
`_`, then letters, digits and `_`. The words `dim const fn let var for in
return` are keywords. A number is digits, then optionally `.` and digits, then
optionally `e` or `E`, an optional `+` or `-`, and digits. A part that does
not fit this in full is not part of the number, so `0..4` is `0`, `..`, `4`.
A number without point and exponent is whole. The symbols are
`( ) [ ] { } , ; : = + - * / @ -> ..`, and the longest one is taken.

A number's value is the nearest `float64`, rounded to `float32`.

**Grammar.**

```text
program   = item*
item      = "dim" name "=" whole ("," name "=" whole)* ";"
          | "const" name "=" ["-"] number ";"
          | "fn" name "(" [param ("," param)*] ")" "->" dims block
param     = name ":" dims
dims      = "[" [name ("," name)*] "]"
block     = "{" statement* "}"
statement = "let" name "=" expr ";"
          | "var" name "=" expr ";"
          | name "=" expr ";"
          | "for" name "in" whole ".." whole block
          | "return" expr ";"
expr      = term (("+" | "-") term)*
term      = unary (("*" | "/" | "@") unary)*
unary     = "-" unary | postfix
postfix   = primary ("[" name "=" whole "]")*
primary   = number | name | name "(" [argument ("," argument)*] ")" | "(" expr ")"
argument  = dims | expr
whole     = wterm (("+" | "-") wterm)*
wterm     = wfactor (("*" | "/") wfactor)*
wfactor   = whole number | name | "(" whole ")"
```

**Types.** The type of a value is an ordered list of different dimensions.
Each has a size, which `dim` gives. `[]` is one number, a scalar. `/` between
whole numbers rounds down.

**Names.** Dimensions, constants, functions, parameters, `let`, `var` and
loop names share one space. Nothing is defined twice while the first is
visible. An item sees the items before it, and a function does not see itself.
A name defined in a loop body is visible to the end of the body. A parameter
is visible in its whole function.

A name in an expression is a parameter, `let` or `var`, or a constant, a loop
name or a dimension, which are scalars. In a whole expression it is a
dimension or a loop name.

**Statements.** `let` defines a value, `var` one that can be assigned a value
of the same type. `for i in a..b` runs its body for each `i` from `a` to
`b - 1`. `return` is the last statement of a function and appears only there.

**Operators.** `+ - * /` work on each element. Every dimension of one side
must be in the other. The result has the type of the side with more
dimensions, or of the left side when both have the same ones. The other side
is matched to it by the names, whatever their order, and repeated along the
missing dimensions.

`a @ b` is the matrix product. Both sides have at least two dimensions, and
the last of `a` is the second to last of `b`. `b` has exactly two
dimensions, or as many as `a` with the same ones before the last two. The
result has the dimensions of `a` without the last, then the last of `b`.

`x[d = n]` takes the part of `x` at position `n` of dimension `d`, and has no
`d`.

**Built-in functions.** `x` and `y` are expressions, `d` a dimension, `n` a
whole number token, and `[d, ...]` a list in brackets.

| Call | Result |
| --- | --- |
| `exp log sqrt tanh relu abs (x)` | the operation on each element |
| `sigmoid(x)`, `silu(x)`, `square(x)` | `1 / (1 + exp(-x))`, `x * sigmoid(x)`, `x * x` |
| `max min greater less equal (x, y)` | on each element, matched like `+`; `less(x, y)` is `greater(y, x)` |
| `sum(x, d, ...)`, `mean(x, d, ...)`, `max_over(x, d, ...)` | over the named dimensions, or over all when none is named |
| `softmax(x, d)`, `log_softmax(x, d)` | along `d` |
| `permute(x, d, ...)` | the dimensions in the order given |
| `reshape(x, [d, ...])` | the same elements in the same order with another type of the same size |
| `rename(x, [d, ...])` | the same tensor, each dimension replaced by one of its size |
| `expand(x, [d, ...])` | `x` matched to the list and repeated along the others |
| `index(d)` | `0, 1, 2, ...` along `d` |
| `one_hot(x, d)` | the type of `x` and then `d`: 1 where the position along `d` equals the element, else 0 |
| `gather(x, y)` | the type of `y` and then that of `x` without its first dimension: for each element of `y`, that part of `x` |
| `conv(x, y, d, d, n, n)` | see below |

`conv(images, filters, rows, columns, stride, pad)` takes `images` of type
`[b, c, h, w]` and `filters` of type `[o, c, p, q]` and gives
`[b, o, rows, columns]`. Element `(i, j, r, s)` is the sum over `c`, `u` and
`v` of `images[i, c, r * stride + u - pad, s * stride + v - pad]` times
`filters[j, c, u, v]`, where images are 0 outside their edges.
The size of `rows` must be `(h + 2 * pad - p) / stride + 1` rounded down, or 0
if `h + 2 * pad < p`, and the same for `columns`.

## 4. Errors In Programs

The first error is reported, as

```text
error at <line>:<column>: <message>
<the source line>
<column - 1 spaces>^
```

Lines and columns count from 1 and columns count bytes. The source line is
printed as it is, without `\n`. First the whole source is split into tokens,
then all of it is parsed, then it is checked: the items in order, the
statements in order, and in an expression the parts from left to right before
the whole. A part in backquotes is the text of the token or name.

**Tokens.** `unexpected character`, and for a byte from 33 to 126 a space and
the character in backquotes. `number is too large`, at the number: a whole one
above 1000000000, or another that is infinite as a `float32`.

**Parsing.** `expected <what>, found <token>` at the token that does not fit.
The token is in backquotes, or is `end of program`, whose position is just
after the last token (1:1 without any). `<what>` is a symbol or keyword in
backquotes, or one of:

- `` `dim`, `const` or `fn` `` for an item
- `a name`
- `a number` after `const name =` and an optional `-`
- `a statement`, for a token that starts none, and is not `}`
- `an expression`
- `a whole number`, for a token that starts no `wfactor`

After a list element the message asks for the symbol that ends the list, and
after a complete expression for the symbol that must follow it. After a name
that starts a statement it asks for `` `=` ``. A `(` after a name in an
expression always starts a call, and a `[` after a `postfix` a selection. The
nesting of expressions, whole expressions and blocks is at most 100, which
tests do not go beyond.

**Checking.** Position: a definition's own name for errors about it; for an
expression, its operator, `-`, the name of its call, the `[` of a selection,
its number or its name. Types print as `[a, b]`.

| Message | When, and where |
| --- | --- |
| `` `x` is already defined `` | at the second name |
| `` `sum` is a built-in function `` | any definition with such a name, tested first |
| `` dimension `a` must be from 1 to 1000000, not 0 `` | at its name |
| `` unknown name `x` `` | in an expression or whole expression, or as the target of an assignment |
| `` `x` is not a whole number `` | another visible name in a whole expression |
| `division by zero` | at the `/` of a whole expression |
| `whole number is out of range` | a result above 1000000000 or below its negative, at the operator |
| `` unknown dimension `a` `` | in a type or as an argument, at the name |
| `` dimension `a` is repeated `` | in a type, or in the dimensions that an argument list names, at the second |
| `a tensor has more than 16777216 elements` | at the first dimension of a written type; for an expression, after its other errors |
| `` statement after `return` `` | at the first token of that statement |
| `` `return` inside a loop `` | at `return` |
| `` `f` does not return a value `` | at the function's name, after its statements |
| `` `x` is not a variable `` | an assignment to any other visible name, at that name; tested before its value |
| `` `x` has type [a] and cannot hold [b] `` | an assignment, at the value |
| `` `f` returns [a] but its type is [b] `` | at the returned value |
| `` unknown function `f` `` | at the name, before the arguments |
| `` `f` takes 2 arguments, not 1 `` | the same for functions and built-in ones; `1 argument` |
| `` `sum` takes at least 1 argument `` | without any, for `sum`, `mean`, `max_over` and `permute` |
| `` argument 2 of `f` must be [a], not [b] `` | for functions, at the argument, when each argument has been checked |
| `expected a value` | a list in brackets where an expression belongs, at its `[` |
| `expected a dimension` | an argument that is not a single name, at the position of that expression, or at its `[` |
| `expected a list of dimensions` | at the argument |
| `expected a whole number` | in the same way, an argument that is not a whole number token, at the argument |
| `` [a, b] has no dimension `c` `` | an existing dimension that the value lacks, at the name |
| `[a, b] and [b, c] do not match` | elementwise operations |
| `` `@` needs two dimensions on each side, not [a] and [b] `` | when a side has fewer |
| `` `@` needs the last of [a, b] to be the second to last of [c, d] `` | |
| `` `@` needs the same leading dimensions in [a, b, c] and [d, c, e] `` | |
| `` dimension `a` would be repeated `` | the result of `@`, `one_hot`, `gather` or `conv`, the first that repeats |
| `` `permute` must name every dimension of [a, b] `` | when some is missing |
| `[a, b] has 6 elements and [c] has 4` | `reshape` |
| `` `rename` needs 2 dimensions, not 1 `` | the number of dimensions of the value first; `1 dimension` |
| `` `a` has size 2 and `b` has size 3 `` | `rename`, the first that differ |
| `[a] does not expand to [b, c]` | |
| `` `gather` needs a table with a dimension `` | when the first argument is a scalar |
| `` `conv` needs four dimensions on each side, not [a] and [b] `` | |
| `` `conv` needs the same second dimension in [a, b, c, d] and [e, f, g, h] `` | |
| `the stride must be at least 1` | at the argument |
| `` `conv` gives 5 by 5, not 4 by 4 `` | the sizes of rows and columns |

In a call the number of arguments is tested first. Then each argument is
checked from left to right, with its kind and any error of its own (a
dimension must exist, then be in the first argument's type for the functions
that reduce, `softmax`, `log_softmax` and `permute`, then not be repeated).
Then come the errors of the call in the order of the table. In a `let`, `var`, `for` or
`dim`, the value or the range is checked before the new name, and the size of a
dimension after it. A function checks its name, then for each parameter the
name and the type, then the type of the result, then the statements. Inside a
function its own name cannot be defined again, but it is an unknown name and an
unknown function. `x[d = n]` checks `x`, then
`d`, then the names in `n`. Whole expressions in `dim` are computed while
checking.

Whole expressions in function bodies are computed when a function is lowered.
Lowering has these errors, with the same form and the position in the
function where they occur:

- `division by zero` and `whole number is out of range`
- `a loop has more than 1000 steps`, at the `for`
- `` position 4 is outside dimension `a` of size 4 ``, at the `[`

## 5. The Graph

A graph is a list of nodes numbered from 0. A node's inputs come before it. It
has an operation, a shape (a list of sizes) and attributes. The graph also has
outputs, each a label and a node.

| Operation | Attributes | Meaning |
| --- | --- | --- |
| `input` | name | a parameter |
| `const` | value | this value everywhere |
| `index` | | 0, 1, 2, ..., with one axis |
| `neg exp log sqrt tanh relu abs` | | one input |
| `add sub mul div max min greater equal` | | two inputs of the node's shape |
| `sum`, `max_over` | axes, ascending | reduces them and removes them from the shape |
| `permute` | order | axis `i` of the result is axis `order[i]` of the input |
| `reshape` | | the same elements in another shape |
| `broadcast` | keep, ascending | axis `i` of the input becomes axis `keep[i]`, and the others repeat |
| `pick` | axis, at | that position of the axis, without the axis |
| `place` | axis, at | the reverse: zeros, with the input at that position of a new axis |
| `matmul` | whether each side is transposed | the product over the last two axes. The axes before them are equal |
| `gather` | | inputs: table, positions |
| `scatter` | | inputs: positions, values. Zeros of the shape of the table, and each value added at its position |
| `softmax`, `log_softmax` | | along the last axis |
| `conv` | stride, pad | inputs: images, filters |
| `conv_images` | stride, pad | inputs: a gradient of the result, filters. The gradient for the images |
| `conv_filters` | stride, pad | inputs: images, a gradient of the result. The gradient for the filters |
| `fused` | steps | a small program for each element |

`softmax` subtracts the largest value first. `log_softmax` is `x - m -
log(sum(exp(x - m)))` with `m` the largest.

**Text.** The first line is `graph <function> nodes=<n>`. Each node is
`%<id> = <operation>`, a space and `%<id>` for each input, the attributes, and
` : [2, 3]` for the shape. Then a line `output <label> %<id>` for each output.
The attributes print as:

```text
%0 = input x : [2, 3]
%1 = const 0.5 : []
%2 = sum %0 axes=[0, 1] : []
%3 = permute %0 order=[1, 0] : [3, 2]
%4 = broadcast %1 keep=[] : [2, 3]
%5 = pick %0 axis=0 at=1 : [3]
%6 = matmul %0 %0' : [2, 2]
%7 = conv %5 %6 stride=1 pad=0 : [1, 1, 2, 2]
%8 = fused %0 %4 { t0 = mul a0 a1; t1 = add t0 0.5 } : [2, 3]
```

`'` follows a transposed input of `matmul`. `place` prints as `pick`, and
`max_over`, `conv_images` and `conv_filters` as `sum` and `conv`. (The lines
above are examples and not one graph.) In a fused node `a0`, `a1`, ... are its
inputs, `t0`, `t1`, ... its steps, and constants stand for themselves. The last
step is the result.

## 6. Lowering

`lower f` makes the graph of a function. First comes an `input` node for each
parameter. Then the statements are followed, loops step by step, and each
expression adds its nodes after those of its parts, left to right. A call of a
function lowers its arguments and then the body, in place. The one output has
the label `value`. A function that returns a parameter has that `input` as its
output.

Formulas below add their nodes in the same way: for `mul(x, sub(c(1), y))`
the constant, `sub`, `mul`. `c(v)` adds `const v` in the shape of the
operation that uses it. Every use adds a new node.

- A number, constant, loop name or dimension used as a value is a `const` of
  shape `[]`. A name of a value adds nothing.
- **Matching** a node to a type: if its dimensions, taken in the order that
  they have in the target, are not in their present order, add a `permute` to that
  order. Then, if the target has more dimensions, add a `broadcast`.
- `+ - * /`, `max`, `min`, `greater`, `equal`: match the left, match the right,
  then the operation. `less(x, y)` matches `x`, then `y`, then adds
  `greater(y, x)`.
- `-x` is `neg`. `sigmoid(x)` is `div(c(1), add(c(1), exp(neg(x))))`,
  `silu(x)` is `mul(x, sigmoid(x))` and `square(x)` is `mul(x, x)`.
- `@`: if the right side has two dimensions and the left more, `reshape` the
  left to `[all others together, last]`, add `matmul`, and `reshape` to the result's shape.
  Otherwise `matmul`.
- `sum` and `max_over` add one node, or nothing for a scalar argument. `mean`
  is `mul(s, c(1 / n))` with `s` that sum and `n` the number of elements in
  each sum, where `1 / n` is a `float64` division rounded to `float32`. It adds
  the `mul` for a scalar too.
- `softmax` and `log_softmax`: on the last dimension, one node. Otherwise a
  `permute` that moves the dimension to the end and keeps the order of the others, the
  operation, and the `permute` back.
- `permute` and `reshape` always add their node. `rename` adds none. `expand`
  matches.
- `one_hot(x, d)`: `broadcast` of `x` that keeps all its axes, `index`,
  `broadcast` of it that keeps the last axis, and `equal` of the two.
- `index`, `gather`, `conv` and `x[d = n]` (as `pick`) add one node.

## 7. Differentiation

`differentiate` extends a lowered graph whose output has shape `[]` with the
gradient of the output for some inputs, all unless they are named.

A node **needs** a gradient if it is one of those inputs or has an input
that needs one. `index`, `greater` and `equal` never do, and `gather` only
because of its table. If the output needs one, its gradient is a new
`const 1`. Then the nodes that were there before are visited from the last to
the first. For one that needs a gradient and has one, `g`, each of its inputs that needs
one, in order, receives a contribution by this table, where `y` is the
node itself. The first contribution becomes the input's gradient. A later one
is added after its own nodes: `add(old, new)`.

| Node | Contribution |
| --- | --- |
| `neg(x)` | `neg(g)` |
| `exp(x)` | `mul(g, y)` |
| `log(x)` | `div(g, x)` |
| `sqrt(x)` | `mul(div(g, y), c(0.5))` |
| `tanh(x)` | `mul(g, sub(c(1), mul(y, y)))` |
| `relu(x)` | `mul(g, greater(x, c(0)))` |
| `abs(x)` | `mul(g, sub(greater(x, c(0)), greater(c(0), x)))` |
| `add(a, b)` | `g`; `g` |
| `sub(a, b)` | `g`; `neg(g)` |
| `mul(a, b)` | `mul(g, b)`; `mul(g, a)` |
| `div(a, b)` | `div(g, b)`; `neg(div(mul(g, y), b))` |
| `max(a, b)` | `mul(g, greater(a, b))`; `mul(g, sub(c(1), greater(a, b)))` |
| `min(a, b)` | `mul(g, greater(b, a))`; `mul(g, sub(c(1), greater(b, a)))` |
| `sum(x)` | `broadcast(g)` to the shape of `x`, keeping the axes that were not summed |
| `max_over(x)` | with `keep` the axes that were not reduced: `mul(broadcast(g), equal(x, broadcast(y)))` |
| `permute(x)` | `permute(g)` with the inverse order |
| `reshape(x)` | `reshape(g)` to the shape of `x` |
| `broadcast(x)` | `sum(g)` over the axes that are not in `keep` |
| `pick(x)` | `place(g)` with the same attributes |
| `matmul(a, b)` | `matmul(g, permute(b))`; `matmul(permute(a), g)`, where `permute` swaps the last two axes |
| `gather(t, p)` | `scatter(p, g)` in the shape of `t` |
| `softmax(x)` | `mul(y, sub(g, broadcast(sum(mul(g, y)))))`, the sum over the last axis and the `broadcast` back to it |
| `log_softmax(x)` | `sub(g, mul(exp(y), broadcast(sum(g))))` in the same way |
| `conv(a, b)` | `conv_images(g, b)`; `conv_filters(a, g)` |

An input without a gradient at the end gets a new `const 0` in its shape. These
come last, in the order of the outputs. The outputs are `value`, then
`grad <name>` for each input in the order of the command, or of the
parameters.

## 8. Passes

A pass makes a new graph from the old one. `fold`, `simplify`, `layout` and
`cse` go through the old nodes in order. Each node's inputs are replaced by
the nodes that now stand for them, and then the first rule that fits, if any,
is applied once. A rule names a node of the new graph that stands for this
one, or adds new nodes, the last of which stands for it. Without a rule the
node is added. The outputs follow. Nodes that nothing uses any more stay until
`dead`. A pass counts the nodes to which a rule applied.

Rules look at nodes of the new graph. "`b` is 0" means a `const` node whose
value equals 0. `const(v)` adds a constant node in the shape of the present node
unless a rule says otherwise. `z` is any node.

**fold.** All inputs are `const`, and the operation is one of these: one or
two inputs on each element: `const` of the result. `permute`, `reshape`,
`broadcast`, `pick`, `max_over`: `const` of the input's value. `sum`: `const`
of the value times the number of elements in each sum, both as `float32`.

**simplify**, by operation, in this order:

- `add(a, b)`: `b` is 0: `a`. `a` is 0: `b`. `a` is a `const` and `b` is
  not: `add(b, a)`. `a` and `b` are the same node: `mul(a, const(2))`.
  `b` is `neg(z)`: `sub(a, z)`. `a` is `neg(z)`: `sub(b, z)`. `b` is a
  `const` and `a` is `add(z, k)` with `k` a `const`: `add(z, const(k + b))`.
- `sub(a, b)`: `b` is 0: `a`. `a` is 0: `neg(b)`. The same node: `const(0)`.
  `b` is `neg(z)`: `add(a, z)`.
- `mul(a, b)`: `b` is 1: `a`. `a` is 1: `b`. `a` or `b` is 0: `const(0)`.
  `a` is a `const` and `b` is not: `mul(b, a)`. `b` is -1: `neg(a)`. `a` is
  `neg(u)` and `b` is `neg(v)`: `mul(u, v)`. `b` is a `const` and `a` is
  `mul(z, k)` with `k` a `const`: `mul(z, const(k * b))`.
- `div(a, b)`: `b` is 1: `a`. `a` is 0: `const(0)`. `b` is a `const` other
  than 0 whose `1 / b` is finite as a `float32`: `mul(a, const(1 / b))`.
- `neg(a)`: `a` is `neg(z)`: `z`. `a` is `sub(u, v)`: `sub(v, u)`.
- `log(a)`: `a` is `exp(z)`: `z`.
- `relu(a)`: `a` is a `relu`: `a`.
- `abs(a)`: `a` is an `abs`: `a`. `a` is `neg(z)`: `abs(z)`.
- `max(a, b)`, `min(a, b)`: the same node: `a`.
- `sum(a)`: `a` is `broadcast(z)` and the summed axes are exactly those that
  are not in its `keep`: `mul(z, const(n))` with `n` the number of elements in
  each sum.

**layout**:

- `permute(a)`: the order is `0, 1, 2, ...`: `a`. `a` is `permute(z)`: one
  `permute` of `z`. The axes of size other than 1 keep their order:
  `reshape(a)`.
- `reshape(a)`: `a` has this shape: `a`. `a` is `reshape(z)`: `reshape(z)`.
- `broadcast(a)`: `a` has this shape: `a`. `a` is `broadcast(z)`: one
  `broadcast` of `z`.
- `sum(a)`, `max_over(a)`: all reduced axes have size 1: `reshape(a)`.
  `a` is the same operation of `z`: one reduction of `z`.
- `matmul(a, b)`: `a` is a `permute` of `z` that swaps the last two axes and
  leaves the others: `matmul` with `z` and the first transposition turned over.
  Else the same for `b`.

**cse.** An earlier node of the new graph has the same operation, attributes,
shape and inputs: that node. For `add`, `mul`, `max`, `min` and `equal` the order of the
inputs does not matter. Constants are the same if their constant texts
are.

**dead** removes the nodes that no output needs, except `input`s, and counts
them. The others keep their order.

**fuse.** Call the operations with one or two inputs on each element simple. A
simple node joins its reader when it is not an output, exactly one node reads
it (once or twice), and that one is simple. Joined nodes form a group, whose last
node is its root. A group with at least two nodes, or whose node reads a `const`,
becomes one `fused` node in the root's place, and its other nodes go away. The
steps are the group's nodes in order. The inputs are the nodes outside the
group that are not `const`, in the order in which the steps, and in them the
operands, first name them. `const` operands become constants of the
steps. The pass counts the `fused` nodes that it makes. The `const` nodes stay
until `dead`. Existing `fused` nodes are not simple.

**optimize** repeats rounds of `fold`, `simplify`, `layout`, `cse`, `dead`
until a round changes nothing, at most 10, then runs `fuse` and `dead`.

## 9. The Memory Plan

All tensors live in one block of `float32`s. Offsets and sizes count elements,
and a tensor takes its size rounded up to a multiple of 16.

The **readers** of a node are the nodes that have it as an input, and the
readers of every `reshape` of it, and of those in turn. A node's **last use**
is the largest number of a reader, or of a `reshape` counted here, or the node
itself without any, and never if it or one of these `reshape`s is an output.

`input`s come first, one after the other, and keep their place for good. Then
for each other node, in order:

1. A `reshape` shares the place of its input.
2. A simple or `fused` node reuses the place of the first of its inputs whose
   place does not belong to an `input` and whose last use is this node. The
   place then has the last use of this node. The last use of a place is that of
   the node which it was given to last, not counting `reshape`s.
3. Any other node takes a free block: the smallest that is large enough, the
   lowest of those. It takes the start, and the rest stays free. If there is
   none and a free block touches the end of the arena, the node starts there and
   the arena grows by what is missing. Otherwise it starts at the end.
4. Then every place whose last use is this node becomes free. Free
   blocks that touch are one block.

`arena` is the size at the end, and `unshared` the sum of the rounded sizes of
all nodes. The text:

```text
plan arena=<n> unshared=<n>
%0 input at 0 size 6
%3 matmul at 48 size 32
%4 reshape shares %3
%5 fused reuses %3
```

`size` is the number of elements, not rounded. `reuses` names the input.

## 10. Running

A run computes the nodes in order, as they stand in the graph. Inputs that
were never set hold zeros.

`gather` and `scatter` need whole positions within the table. The first bad
one, in node order and then in element order, ends the run with
`` error: position 7.0000 is outside a table of 4 rows ``, the value in fixed text.

**Training** repeats: run, then for each gradient output subtract the rate times
the gradient from its input, in `float32`. All gradients are taken
before any input changes.

**The gradient check** of an input runs once for the gradient `a`, and then for each
element `v` runs with `f32(v + 0.01)` and `f32(v - 0.01)` in its
place. The slope `n` is the difference of the two values divided by the
difference of the two elements, in `float64`. An element is bad unless
`|a - n| <= 0.01 * max(1, |a|, |n|)`. The input is as before at the end.

## 11. Scripts

A script is lines, each a command. A line is cut at `\n`, and spaces, tabs and `\r`
at both ends are dropped. An empty line or one that starts with `#` does
nothing. For the others `> ` and the line are printed, and then the output of the
command. Words of a command are separated by spaces.

| Command | Output |
| --- | --- |
| `program` | takes the lines up to one that is `end` as the source, as they are, each with `\n`, and prints `ok dims=<n> constants=<n> functions=<n>` or the error |
| `tokens <line>` | `<line>:<column> <kind> <text>` for each token of that line of the last source, `kind` being `name`, `keyword`, `number` or `symbol`. Nothing if the source has a token error |
| `tree <f>` | the function, see below |
| `types <f>` | a line `<name>: <type>` for each parameter, `let` and `var` in order, then `returns <type>` |
| `lower <f>` | `lowered <f> nodes=<n>` or the error of section 4 |
| `differentiate [<input>...]` | `differentiated nodes=<n>` |
| `pass <name>` | `pass <name> changed=<n> nodes=<n>`; the names are those of section 8 |
| `optimize` | for each round `round <i> fold=<n> simplify=<n> layout=<n> cse=<n> dead=<n> nodes=<n>`, `i` from 1, then `fuse=<n> nodes=<n>` with the nodes after `dead` |
| `graph` | the graph's text |
| `plan` | the plan's text |
| `set <input> <number>...` | nothing. A number may have a `-` and is else as in section 3, whole ones up to 1000000000 |
| `fill <input> <seed> <low> <high>` | nothing. The state starts at `seed`, from 1 to 2147483646, and each element is `f32(low + (high - low) * (next() % 257) / 256)`, computed in `float64` from left to right, with `low` and `high` as `float64` values |
| `show <input>` | the input as `run` prints an output, with its name as the label |
| `run` | for each output a line `<label> <shape>` and the values |
| `train <steps> <rate>` | `step <i> loss=<value>` for step 1, each multiple of 10 and the last, with the value before the update in fixed text |
| `check <input>` | `check <input> elements=<n> bad=<n>` |

Values print as one line for each index of all axes but the last: two spaces
and the elements in fixed text with a space between them. A scalar prints as one line.

`tree` prints the function's source again:

```text
fn loss(x: [batch, input], w: [input, hidden]) -> []
  let h = relu(((x @ w) + 0.5))
  for i in 0..(layers - 1)
    h = (h * g[layers = i])
  return mean(h, batch)
```

Each binary operation has parentheses around it, unary minus is `-` and its
operand, a number has the text of its token, and arguments are separated by
`, `. Parentheses of the source do not appear in themselves. The two bounds of a loop are whole
expressions printed in the same way.

`program` drops the program, the graph and the values, and a program with an
error leaves none. `lower` drops the graph and the values, also when it fails.
The other commands keep the values.

A command that cannot be done prints one line. The first of these that
applies is used:

- `error: unknown command`
- `error: bad arguments`: a wrong number of words or a number that cannot be
  read, is out of its range, or is not whole where it must be (`tokens`:
  0 to 1000000000, `seed`, `steps`: 1 to 1000000; these three are digits only), a pass that does not exist,
  or an input named twice after `differentiate`. `tree`, `types`, `lower`,
  `pass`, `show` and `check` take one word, `fill` four, `train` two, `set` and
  `differentiate` any number after their first, and the rest none.
- `error: no program`: `tree`, `types` and `lower` without one, `tokens`
  before the first `program`
- `` error: unknown function `f` ``: `tree`, `types`, `lower`
- `error: no graph`: all that follow `lower` in the table, without a graph
- `error: the graph is already optimized`: `differentiate` after a
  `pass` or `optimize`
- `error: the graph is already differentiated`: `differentiate`
- `error: the value must have type []`: `differentiate`
- `` error: unknown input `x` ``
- `` error: `x` needs 4 values, not 3 ``: `set`
- `error: the graph is not differentiated`: `train`; and `check` when the
  graph is not, or has no gradient for that input
- the error of section 10

`end` alone is an unknown command. A `program` without `end` takes all
lines to the end of the file.

## 12. Benchmark

`next()` starts from state 9001 here. `pick(n)` is `next() % n`. `text` is
what this section collects, `loss` the value of a run, and "the stages" of a
graph the text of `graph` and then of `plan`.

For each program `k` from 0 to `programs - 1`:

1. `batch = 2 + pick(4)`, `width = 4 * (1 + pick(4))`, `other = 4 + pick(8)`,
   `steps = 2 + pick(3)`, in this order. The source is these lines, with the
   numbers in place, and `L = 4 + pick(5)` lines in the middle, for each
   of which `r = pick(8)` chooses one, and `<j>` is the line's number from 0:

   ```text
   dim batch = <batch>, width = <width>, other = <other>, steps = <steps>;
   fn loss(x: [batch, width], y: [batch, width], w: [width, other], u: [other, width], s: [steps, width], b: [width]) -> [] {
       var h = x;
   0:  h = tanh(h @ w) @ u + b;
   1:  h = h * 1.0 + 0.0 * x;
   2:  h = permute(permute(h, width, batch) * 2.0, batch, width) / 2.0;
   3:  for i in 0..steps { h = h + s[steps = i] * 0.1; }
   4:  h = h + relu(h + b) * 0.5 - relu(b + h) * 0.25;
   5:  let p<j> = softmax(h, width); h = h + p<j> * mean(h, width);
   6:  h = tanh(exp(log(abs(h) + 1.0)) * (3.0 - 2.0) - (1.0 + 1.0));
   7:  h = reshape(reshape(h, [width, batch]), [batch, width]) - max(h, -h) * 0.125;
       return mean(square(h - y));
   }
   ```

   Every line inside the function starts with four spaces. The line's number
   and `:` are not part of it. Lines end with `\n`.
2. Write the source to `<dir>/program<k>.txt` and read it back. Parse
   and check it. Add the `tree` of `loss` to `text`.
3. Lower `loss`, plan it, and fill its inputs in order as `fill` does: `seed`
   is `next()`, `x` and `y` from -1 to 1 and the others from -0.5 to 0.5. Run
   it for `v0`. `nodes` grows by the nodes of the graph after `differentiate`
   for all inputs, before any pass.
4. Optimize, and add the stages to `text`. `optimized`, `arena` and `unshared`
   grow by the numbers of the optimized graph.
5. Run it with the same inputs for `v1`. `agree` grows by 1 if
   `|v0 - v1| <= 0.001 * max(1, |v0|)`.
6. When `k % 8 == 0`, `bad` grows by that of the gradient check of `b`.
7. Train 3 steps at rate 0.05. `generated` is the sum of the losses of the
   third steps, in `float64`.

Then the three models below, in order, with their source as it is here, from
the `dim` line to the last `}`, each line ended by `\n`. For each: write it to
`<dir>/<name>.txt`, read, parse and check it, lower `loss` and differentiate
it for the inputs not marked as data. `nodes` grows as above. Optimize, add
the stages to `text`, and add the other numbers as above. Fill the inputs that
are not data, in order, from -`r` to `r`, with `next()` as the seed
and `r` as given. Then train `steps` steps at the given rate, where each
step first makes new data as described, with `next()` in the order written. The
model's number is the loss of its last step.

**mlp**, `r` 0.3, rate 0.1. Data: for each row of the batch, each element of
`x` in order is `v = f32((next() % 2001 - 1000) / 1000)`, and then the row's
`labels` is the position of the largest of its first `classes` elements, the first
of equal ones.

```text
dim batch = 64, input = 32, hidden = 96, inner = hidden, classes = 4, layers = 2;

fn layer(h: [batch, hidden], w: [hidden, inner], b: [hidden]) -> [batch, hidden] {
    return h + relu(rename(h @ w, [batch, hidden]) + b);
}

fn loss(x: [batch, input], labels: [batch], first: [input, hidden], w: [layers, hidden, inner], b: [layers, hidden], last: [hidden, classes]) -> [] {
    var h = tanh(x @ first);
    for i in 0..layers {
        h = layer(h, w[layers = i] / 4.0, b[layers = i]);
    }
    let scores = log_softmax(h @ last, classes);
    return -mean(sum(scores * one_hot(labels, classes), classes));
}
```

**transformer**, `r` 0.2, rate 0.1. Data: for each row, `t = next() % vocab`,
and then for each position `tokens` is `t`, `t = (t * 3 + 7) % vocab`, and
`targets` is the new `t`.

```text
dim batch = 4, seq = 32, keys = seq, vocab = 48, model = 48, model_out = model, heads = 4, head = model / heads, wide = 2 * model;
const tiny = 0.00001;

fn norm(x: [batch, seq, model], gain: [model]) -> [batch, seq, model] {
    let centered = x - mean(x, model);
    return centered / sqrt(mean(square(centered), model) + tiny) * (1.0 + gain);
}

fn split(x: [batch, seq, model]) -> [batch, heads, seq, head] {
    return permute(reshape(x, [batch, seq, heads, head]), batch, heads, seq, head);
}

fn attention(x: [batch, seq, model], wq: [model, model_out], wk: [model, model_out], wv: [model, model_out], wo: [model, model_out]) -> [batch, seq, model] {
    let q = split(rename(x @ wq, [batch, seq, model]));
    let k = rename(split(rename(x @ wk, [batch, seq, model])), [batch, heads, keys, head]);
    let v = rename(split(rename(x @ wv, [batch, seq, model])), [batch, heads, keys, head]);
    let later = greater(expand(index(keys), [seq, keys]), index(seq));
    let scores = q @ permute(k, batch, heads, head, keys) / sqrt(head) - later * 1000.0;
    let mixed = permute(softmax(scores, keys) @ v, batch, seq, heads, head);
    return rename(reshape(mixed, [batch, seq, model]) @ wo, [batch, seq, model]);
}

fn loss(tokens: [batch, seq], targets: [batch, seq], embed: [vocab, model], place: [seq, model], wq: [model, model_out], wk: [model, model_out], wv: [model, model_out], wo: [model, model_out], g1: [model], g2: [model], up: [model, wide], down: [wide, model], out: [model, vocab]) -> [] {
    var h = gather(embed, tokens) + place;
    h = h + attention(norm(h, g1), wq, wk, wv, wo);
    h = h + silu(norm(h, g2) @ up) @ down;
    let scores = log_softmax(h @ out, vocab);
    return -mean(sum(scores * one_hot(targets, vocab), vocab));
}
```

**convnet**, `r` 0.3, rate 0.05. Data: for each image, `q = next() % 4` is its
`labels`, and each of its pixels in order is `f32((next() % 1001) / 2000)`,
plus 0.5 (in `float64`, before the rounding) if it is in quarter `q`, where
the quarter of a pixel is 2 if its row is at least 8, else 0, plus 1 if its
column is at least 8.

```text
dim batch = 8, one = 1, rows = 16, cols = 16, first = 6, second = 12, size = 3, side = 3;
dim halfrows = rows / 2, halfcols = cols / 2, down = 2, across = 2;
dim quarterrows = 4, quartercols = 4, flat = second * quarterrows * quartercols, classes = 4;

fn loss(images: [batch, one, rows, cols], labels: [batch], k1: [first, one, size, side], b1: [first], k2: [second, first, size, side], b2: [second], w: [flat, classes]) -> [] {
    let a = relu(conv(images, k1, rows, cols, 1, 1) + b1);
    let p = max_over(reshape(a, [batch, first, halfrows, down, halfcols, across]), down, across);
    let c = relu(conv(p, k2, quarterrows, quartercols, 2, 1) + b2);
    let scores = log_softmax(reshape(c, [batch, flat]) @ w, classes);
    return -mean(sum(scores * one_hot(labels, classes), classes));
}
```

At the end write `text` to `<dir>/stages.txt`, read it back, and take the
64-bit FNV-1a hash of its bytes: start from 14695981039346656037, and for each
byte XOR it in and multiply by 1099511628211, wrapping. `stages` is the number
of bytes. The losses print in digits after the point as below,
rounded as in section 2.

```text
autograd_compiler programs=<n> steps=<n> nodes=<n> optimized=<n> arena=<n> unshared=<n> agree=<n> bad=<n> generated=<2 digits> mlp=<3 digits> transformer=<3 digits> convnet=<3 digits> stages=<n> checksum=<hash>
```

## 13. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file
  with the standard library and common crates. It uses the same methods as the
  Aura version: a list of nodes that each pass copies, sharing by a map from a
  node's text, a sorted list of free blocks, one arena with offsets, plain
  loops over the elements, matrix products in the order rows, inner, columns
  (rows, columns, inner if the right side is transposed), and fused programs
  that work on blocks of 256 elements.
- **Expert Rust** may change every data structure, algorithm and dependency,
  use `unsafe` and SIMD, and use one thread. It keeps the language and the
  output.
- **Aura** follows the same file in ordinary Aura with contracts.
- Every version runs on one thread.
- No tensor, autograd or compiler library may be linked. A matrix product
  library is allowed in the expert version.
