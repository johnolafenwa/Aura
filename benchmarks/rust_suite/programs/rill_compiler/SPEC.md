# Rill Compiler

Compile a small typed language for pricing and inventory rules. A program
contains integer and Boolean functions with local variables, control flow
and calls. Build a checked intermediate form, optimize it, emit stack
bytecode and run the result. All input is generated here under MIT.

## Commands

- `rill_compiler N` generates, compiles and exercises N pricing functions.
- `rill_compiler run FILE` compiles a source file and calls `main()`.
  Print each value from a print statement on a separate line. Then print
  `return VALUE`. Use lowercase Boolean literals and decimal integers.
- `rill_compiler check FILE` compiles without executing. Print
  `ok functions=F parameters=P locals=L`. Count declarations in the
  source, including unreachable ones. Exclude parameters from L.
- `rill_compiler eval FILE FUNCTION ARG...` calls a named function with
  signed decimal integer or Boolean arguments. Output follows run.

A language error prints `error KIND` to standard output with successful
process status for testing. Keep any earlier print output. Test inputs
contain one independent defect each. All files are ASCII and fit memory.
No interactive prompt or network.

## Grammar

Whitespace separates tokens. Skip line comments beginning with // and
non-nested block comments between /* and */. Names start with a letter
or underscore and continue with those or digits. Names are case-sensitive.
Reserve all keywords, types and Boolean literals. Use longest operators.
Integer literals are nonnegative decimal, hexadecimal with 0x or binary
with 0b. Allow underscores between digits. Literals fit 0 to 1,000,000,000.

```text
program    = function+
function   = "fn" NAME "(" [params] ")" "->" type block
params     = NAME ":" type ("," NAME ":" type)*
type       = "int" | "bool"
block      = "{" statement* "}"
statement  = ("let" | "var") NAME ":" type "=" expression ";"
           | NAME assignment expression ";"
           | "print" expression ";"
           | "assert" expression ";"
           | "return" expression ";"
           | "if" expression block ["else" block]
           | "while" expression block
           | "break" ";" | "continue" ";" | block
assignment = "=" | "+=" | "-=" | "*=" | "/=" | "%="
primary    = INTEGER | "true" | "false" | NAME | "(" expression ")"
           | NAME "(" [expression ("," expression)*] ")"
```

Expressions from lowest precedence to highest follow. Binary operators
associate left. The conditional and prefix operators associate right.

1. Conditional `condition ? yes : no`.
2. Logical or `||`.
3. Logical and `&&`.
4. Equality `== !=`.
5. Ordering `< <= > >=`.
6. Addition and subtraction `+ -`.
7. Multiplication, division and remainder `* / %`.
8. Prefix `! - +`.
9. Primary.

## Rules

Collect function signatures first. Calls may refer forward or recurse.
Built-ins are reserved function names. Variables have block scope and may
shadow outer bindings. The outer function block includes the parameters.
A declaration becomes visible after its initializer. Parameters and let
bindings are immutable. Assignment finds the closest binding. Functions
and variables use separate namespaces. Check every statement and every
branch before optimization. Each function must return on all paths. A
return, an unconditional returning block or an if with two returning
branches suffices. Do not infer termination from a loop.

Arithmetic and ordering require integers. Equality accepts operands of
one common type. Conditions, logical operators and assertions require
Booleans. Both conditional results must have the same type. There are no
implicit conversions. Assignments, returns and arguments match declared
types. Evaluate operands and arguments left to right. Logical operators
and conditional expressions evaluate only the required branch. Integer
division truncates toward zero. Remainder has the sign of the dividend.
Tests keep arithmetic inside signed 64 bits. A break exits the innermost
loop and a continue starts its next condition test.

| Built-in | Result |
| --- | --- |
| abs(x) | Absolute value |
| min(x,y), max(x,y) | Smaller or larger argument |
| clamp(x,low,high) | min(max(x,low),high) |
| sign(x) | -1, 0 or 1 |
| gcd(x,y) | Nonnegative greatest common divisor, gcd(0,0) is 0 |
| pow(x,n) | Integer power for n from 0 to 30, including 0 to power 0 as 1 |
| even(x) | Boolean divisibility by 2 |
| number(b) | 1 for true and 0 for false |

All inputs and outputs are integers except the two Boolean positions
listed. Report `domain` outside the exponent limits.

| Kind | Condition |
| --- | --- |
| lex | Unknown character, malformed number, excessive literal or unfinished comment |
| syntax | Violation of grammar |
| duplicate | Repeated function, reserved built-in definition or repeated binding in one scope |
| unknown | Unbound variable, missing callee or missing requested entry |
| arity | Argument count mismatch |
| type | Type mismatch |
| immutable | Write to parameter or let binding |
| loop | Control transfer outside loop |
| return | Missing return path |
| zero | Division or remainder by zero at execution |
| assertion | False assertion at execution |
| depth | More than 128 simultaneously active user function calls including entry |

Keep compile-time and run-time errors separate. Constant folding must
preserve traps and output. No invocation in the tests exceeds one million
loop iterations per function call.

## Benchmark

Generate one source file by instantiating this template in order for
i from 0 through N minus one. Replace I with decimal i, R with
`3 + (i * 37 + 11) % 89`, and B with `5 + (i * 13 + 7) % 71`.
The shared helper goes once at the end. There is no main. Count source
functions, parameters and variable declarations as in check.

```text
fn quoteI(units:int, loyal:bool)->int {
    let unit:int = R + 2 * 3;
    var cost:int = units * unit;
    var j:int = 0;
    while j < 4 {
        j += 1;
        if j == 2 && !loyal { continue; }
        cost += (units + j * B) % 17;
    }
    if loyal || units >= 80 {
        cost -= discount(cost, B);
    } else {
        cost += max(1, unit / 5);
    }
    assert cost >= 0;
    return clamp(cost, 0, 50000);
}
fn discount(price:int, rate:int)->int {
    return price * min(rate, 30) / 100;
}
```

Compile the whole program once. For each i in order, invoke quoteI
32 times for t from 0 through 31. Units are
`1 + (i * 47 + t * 19) % 120`. Loyalty is true when
`(i + t) % 3 == 0`. Add every returned value to total. Starting with
zero, update `checksum = (checksum * 131 + value) % 1000000007`.

Print one line with these fields in order.

```text
rill_compiler functions=F parameters=P locals=L calls=C total=T checksum=H
```

C counts only the 32 times N invocations. Input sizes are positive
and at most 500,000. No implementation may substitute the generator's
formula for compiling and calling the functions.

## Implementation

Aura and ordinary Rust use a lexer, recursive descent parser, syntax
tree, signature and scope checks, constant folding, stack bytecode and
a stack machine. Resolve names into numbered slots before execution.
The expert version may choose different data structures or execution
strategies. It still accepts source files and compiles all generated
functions. The test driver accepts one or more executable paths.

## Source Tools

These commands use the original syntax tree after successful checking.
They are available for inspecting user programs outside the timed run.

`rill_compiler format FILE` prints canonical source. Separate functions
with one blank line. Use four spaces per indent, one space before each
opening brace, and put closing braces on their own line except for
` } else {` with no leading space beyond indentation. No trailing spaces.
Parameter and local types follow a colon and a space. Separate parameters
and arguments with comma and space. Surround the arrow, binary operators,
assignment operators, ? and : in a conditional with single spaces.
Print every binary, prefix and conditional expression inside parentheses.
No space follows a prefix operator. Print literals as decimal or lowercase
Booleans. Drop comments and redundant parentheses. Include the final newline.

`rill_compiler calls FILE` prints one line per function in declaration order.
Use the form `NAME direct=D reachable=R recursive=B`. Count distinct user
functions called directly, and distinct user functions reached along
paths of one or more calls. Count self if reachable, including via mutual
recursion. B is true in this case, false otherwise. Include calls in
unreachable branches and short-circuited operands. Exclude built-ins.

The ordinary implementation uses a call graph and visits reachable
vertices once per root. Stack bytecode can use local numeric opcodes
and operand widths. The byte representation need not match between builds.

## Static Analysis

`rill_compiler lint FILE` prints one line per function in source order.

```text
NAME unused=U readonly=R shadow=S dead=D complexity=C output=B trap=B loops=B
```

Use source syntax, including dead code. The first five counts refer
to this function only.

- Count parameters and declarations never read as unused. An assignment
  with = does not read its target. Compound assignment does. Look up the
  initializer in the scope before the declaration.
- Count var declarations never assigned after initialization as readonly.
- Count declarations hiding any visible variable or parameter as shadow.
- Count statements after an unconditional transfer in their block as dead.
  Include their descendant statements, counting an if, while or standalone
  block as one plus its contained statements. A transfer is return, break,
  continue, a standalone block that transfers or an if with both arms
  transferring. A loop always allows fallthrough. Ignore constant values.
- Complexity starts at one. Add one per if, while, conditional expression,
  logical and, or logical or.

The final three fields are lowercase Booleans. Inspect the function
and every directly or indirectly called function. Output indicates
any print. Trap indicates an assertion, division, remainder, division
assignment, remainder assignment or pow call. Loops indicates a while
statement or a reachable cycle in the user call graph. Use the same
graph as calls. Include short-circuited and unreachable expressions.

## Compiler Checks

Ordinary Rust and Aura both bind a typed tree, fold constants, lower to
stack instructions, remove unreachable blocks, analyze stack types and
local initialization, and reuse local slots by liveness and interference
before assembly. Both assemble a packed byte stream with short constants
and slot operands and decode once. Check decoded instructions against
the symbolic listing after relocation. Validate stack heights on
decoded branches before execution. Use an iterative operand stack
and explicit call frames. The opcodes and internal representations
are implementation details. The expert compiler can choose its passes.
