# Verification

`aura verify` proves, before a program runs, that its checks cannot fail.
It reads the same [contracts](/manual/contracts) that `aura run` checks at
run time, and it also proves that no integer overflows, no divisor is zero,
and no list index is out of range. Each check it cannot prove is reported
with the inputs that break it.

```bash
aura verify bank.au
```

`aura verify` needs an SMT solver: [Z3](https://github.com/Z3Prover/z3) or
[cvc5](https://cvc5.github.io/). It runs the solver as a separate program, so
nothing is added to the compiler or to built programs. Install one with your
package manager (`brew install z3`, `apt install z3`, or
`pip install z3-solver`), or with `scripts/install-z3.sh` from the Aura
repository, which installs the version Aura's own tests use. Aura looks for
the solver in a `solver` folder next to the `aura` executable first, then on
`PATH`.

`aura build`, `aura run` and `aura test` also verify the program before
they build or run it. See [Verification in Every Build](#verification-in-every-build).

## Bundled Solver

CLI release archives include Z3 5.3.3. Keep the `solver` directory next
to `aura` when moving an installation. From the unpacked archive root,
check the version and run a proof with the bundled solver.

```bash
bin/solver/z3 --version
bin/aura verify --engine off bank.au
```

On Windows the solver is `bin\solver\z3.exe`. The license is in
`solver/THIRD-PARTY-NOTICES.txt`. Use `--solver` or `AURA_SMT_SOLVER` to
choose another solver. A program you build needs no solver to run.

## What It Proves

`aura verify` proves each of these checks on every path through each
function. The statements a module writes outside every function are
verified as one more function, which reports show as `<module>`:

| Check | Example | Runtime failure it rules out |
| --- | --- | --- |
| overflow | `a + b`, `-x`, `abs(x)`, `x as int32`, `f as int64`, `n as float64` | `AU4002` integer overflow or an inexact or out-of-range conversion |
| overflow | `a << n`, `a >> n`, `a ** n`, `math.floor(x)`, `math.isqrt(n)` | `AU4002` a shift count outside the width, a left shift that loses bits, or a result outside the type; `AU4001` a negative exponent or an argument outside a `math` function's domain |
| division by zero | `a // b`, `a % b` of integers | `AU4004` zero divisor |
| index in range | `xs[i]`, `xs[i] = v`, `xs.pop()` | `AU4003` index out of range |
| inline array index | `row[i]` for `fixed[T, N]` | `AU4031` when the index lies outside `0 <= i < N` |
| key present | `d[k]`, `s.remove(x)` | `AU4003` missing key, `AU4008` missing element |
| built-in | `min(xs)`, `max(xs)` of a collection | `AU4001` empty collection |
| assert | `assert total >= 0` | `AU4001` assertion failed |
| requires | each call of a function with `requires` | `AU4009` at the call |
| ensures | each `return` of a function with `ensures` | `AU4009` on return |
| loop invariant | each loop `invariant` | `AU4009` in the loop |
| decreases | each `decreases` measure of a loop or a recursive function | `AU4009` in the loop or at the recursive call |
| class invariant | constructions and calls of public `mut self` methods | `AU4009` at the check |

`aura verify` also proves that an object of a class with invariants holds
them wherever it crosses a function boundary: at each call of a public
method that only reads `self`, for each argument passed to a function, and
for a function's result and `mut` parameters on return. Each function's
proof assumes the same on its side, so a public getter, or a function that
takes an `Account`, starts from an object that keeps its invariants. No run
checks these places, so while one of them is unproved `aura build` removes
nothing.

The same holds for each such object inside a value that crosses a boundary:

- a field of another object, a tuple item, a member of a union such as
  `Account | None`, an enum payload such as the `Ok` of a `Result`, and an
  element of a list whose elements are modeled
- a function that takes `xs: list[Account]` starts from elements that keep
  their invariants, and a caller proves it of the list it passes
- a field write that breaks an object inside a value is reported where the
  value leaves the function: at the call it is passed to, or on return
- a list built in a loop needs a loop invariant about its elements before
  it is passed on, such as `invariant forall(a in ys, a.balance >= 0)`
- a part the verifier does not model is reported as `AU5104` at the
  boundary: the values of a `dict`, the elements of a nested comprehension,
  rows of a list of lists, and an object deeper than the encoding follows

A call through a function value, or on a trait object, does not show the
verifier which function runs. A function that takes `list[Account]` and is
used as a value, and a value whose fields hold an `Account` and that becomes
a trait object, therefore leave an open check when the invariants of the
objects inside are not proved. Such a function counts as runtime-checked. A
build goes on at the level `contracts` and keeps every check of the whole
program, so a broken invariant stops the run where it does harm, as in `aura
run`. Level `strict` refuses the build.

A method of an `impl Trait for Class:` block cannot be `public`, so no run
checks the class invariants around it. The verifier treats it like a public
method anyway. Its proof assumes the invariants on entry, and a `mut self`
method is proved to hold them again on return. In exchange, each call that
names the method proves the invariants of its receiver, and so does each
conversion of an object to a trait object:

```aura
trait Shape:
    def area(self) -> int64:
        ensures result >= 0


class Square:
    side: int64
    invariant 0 <= self.side and self.side <= 1000


impl Shape for Square:
    def area(self) -> int64:
        return self.side * self.side  # proved: `side` is at most 1000


def main():
    print(Square(side=2).area())  # 4
```

A method that is not `public` may be a helper that repairs its object, so its
proof never assumes the invariants of `self`. It does assume those of the
objects in fields of `self` that it needs, which are the ones it calls a
public method of or passes to a function:

```aura
class Counter:
    count: int64
    invariant self.count >= 0

    public def read(self) -> int64:
        return self.count


class Holder:
    counter: Counter

    def peek(self) -> int64:
        return self.counter.read()  # proved: `self.counter` keeps its invariant
```

In exchange, each call of `peek` proves it, and a `mut self` method proves it
again on return. The method assumes nothing when it, or a function that calls
it, writes a field of such an object directly. The same is true when it is
called from module-level code or from a trait implementation method that does
not assume its class invariant. Make the method `public` there.

A trait implementation method assumes nothing when the program reaches it in
a way that proves nothing about the receiver. Those ways are a call on a union value, a call
in a generic function that the verifier could not copy for its type
arguments, and `Display.display`, which printing calls. When the method
belongs to an imported module, the function that reaches it this way gets an
unsupported class invariant obligation instead.

A function is proved on its own. A call relies only on what its callee
declares: the verifier proves the callee's `requires` at the call, and then
assumes its `ensures`. A call through a trait, on a value whose type is a
type parameter or a trait object, relies on the trait method's contract,
which every implementation is proved to keep. A trait object the function
itself made from a value of a known type is followed more closely: a call on
it relies on that type's own contract, and a `match` type arm on it is
decided. A trait object the function receives, reads from a collection, or
gets from two paths that hold different types may hold any type. A call of a `lemma def` relies on the
lemma's `ensures` the same way; see
[Lemmas](/manual/contracts#lemmas). One more fact about the callee's body
is used, described next. Anything else a caller needs to know must be in
the contract.

A call changes only what its callee can write. After a call, a `mut`
argument keeps the value of every field the callee never writes, so the
`ensures` only has to describe the fields that change:

```aura
class Stack:
    items: list[int64]
    cap: int64
    invariant 0 <= len(self.items) and len(self.items) <= self.cap

    public def push(mut self, x: int64):
        requires len(self.items) < self.cap
        ensures len(self.items) == len(old(self.items)) + 1
        self.items.append(x)


def fill(s: mut Stack):
    requires s.cap == 4 and len(s.items) == 0
    s.push(1)
    s.push(2)  # proved: `push` cannot write `cap`
    assert len(s.items) == 2


def main():
    mut s = Stack(items=[], cap=4)
    fill(s)
```

The verifier reads the fields a function may write from its body and from
the functions it calls. An assignment, a write through a `view mut`, a
method such as `append`, and a `mut` argument of a call each count against
the field they reach. A call whose callee is not known, such as one through
a function value or through a trait, may write any part of its `mut`
arguments.

```aura
def clamp(x: int64, lo: int64, hi: int64) -> int64:
    requires lo <= hi
    ensures lo <= result and result <= hi
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x


def percent(x: int64) -> int64:
    p = clamp(x, 0, 100)
    return p * 1000  # proved: p is at most 100


def main():
    print(percent(250))  # 100000
```

Inside a function, its own `requires` clauses are assumed, since every call
proves them.

The verifier knows the length of a fixed array and treats target C layout queries as constants. Rotations and bit-count methods use the receiver's exact integer width. A memory or atomic load can observe a fresh value. In a program that takes raw addresses, a function that exposes a place, performs a raw store or can reach one through a call or destructor receives an unsupported proof result. Check removal retains that function's checks. Device behavior and interleavings between cores remain the caller's responsibility.

## Loops

A loop is proved one iteration at a time. On entering the loop, the verifier
forgets the value of every local the loop body assigns, and keeps only what
the loop's `invariant` clauses say about them. It proves each invariant on
entry and after every iteration, and the code after the loop learns only
the invariants and the condition that ended the loop. After a `for` loop
over a collection or an iterator, that is every invariant that does not
read the loop target: one that reads it is checked only inside the body
(see [Contracts](/manual/contracts)).

```aura
def sum_to(n: int64) -> int64:
    requires 0 <= n and n <= 1000
    mut i = 0
    mut total = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant 0 <= total and total <= i * 1000
        total += i
        i += 1
    return total


def main():
    print(sum_to(10))  # 45
```

Without the second invariant, `total += i` cannot be proved: nothing would
bound `total` in a later iteration. Three facts need no invariant:

- A local the loop never assigns keeps its value.
- A counter the loop only steps up (`i += 1`) or only steps down stays on its
  side of its entry value. That covers indexes such as
  `for i in range(len(xs))` and `while i < len(xs)`.
- A list keeps its length when the loop only writes its elements, as `xs[i] = v`
  does. With `a[i][j] = v`, `a` and each of its rows keep their lengths. A loop
  that replaces, swaps or resizes rows needs an invariant such as
  `forall(row in a, len(row) == n)`.

A `decreases` measure is proved to stay at least 0 and to get smaller in
every iteration, which proves that the loop ends. On a function, it is
proved to be at least 0 on entry and smaller at every call the function
makes to itself, which proves that the recursion ends:

```aura
def gcd(a: int64, b: int64) -> int64:
    requires a >= 0 and b >= 0
    decreases b
    ensures result >= 0
    if b == 0:
        return a
    return gcd(b, a % b)
```

### Generators

The body of a generator function runs after the call returns, on the values
the call passed, so it is proved with the generator's `requires` clauses
known. Its checks are reported under the generator's name. Each call of the
generator proves the clauses, as for any function:

```aura
from iter import Generator


def countdown(n: int64) -> Generator[int64]:
    requires 0 <= n and n <= 100
    mut i = n
    while i > 0:
        invariant 0 <= i and i <= n
        yield i
        i -= 1


def main():
    for x in countdown(3):
        print(x)  # 3 2 1
```

The generator's locals keep their values across a `yield`. A value the
consumer can also reach, such as an atomic or a queue, is unknown after it,
as after any other step.

An `ensures` clause on a generator states a fact about each item it yields,
with `result` naming the item. Each `yield` checks the clause, and a loop
over the generator a call made knows it for each item, so the `assert`
below is proved:

```aura
from iter import Generator


def countdown(n: int64) -> Generator[int64]:
    requires 0 <= n and n <= 100
    ensures 0 < result and result <= n
    mut i = n
    while i > 0:
        invariant 0 <= i and i <= n
        yield i
        i -= 1


def last(n: int64) -> int64:
    requires 0 <= n and n <= 100
    mut t = 0
    for x in countdown(n):
        assert 0 < x and x <= n
        t = x
    return t
```

The clause reads the parameters as the call passed them, and cannot use
`old(...)`. A run traps at the first item that breaks it. A loop knows the
clause only while its local holds the generator a call made: after a
reassignment on some path, it knows nothing about the items beyond their
type.

## Reports

`aura verify` prints a diagnostic for each check it could not prove, then a
summary line. With one file it exits with status 0 only when every check
was proved.

```text
error[AU5101]: cannot prove integer result in range
 --> scale.au:2:12
  |
2 |     return x * 2
  |            ^
  = note: in `double` (overflow check)
  = note: counterexample: x = 4611686018427387904
verified scale.au: 0 of 1 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 1 proved, 1 runtime-checked, 0 trusted, 0 failed
not proved: 1 failed, 0 not modeled, 0 undecided
```

The second line counts the functions by [status](#function-statuses). When
a check is open, the next line counts the open checks by outcome: failed,
not modeled, and undecided, and the `todo` stubs when there are any. When a
check is undecided, one more line names each function the solver gave up in.

| Code | Meaning |
| --- | --- |
| `AU5101` | The check can fail. The counterexample gives parameter values that make it fail, as far as the solver reports them. An enum parameter shows as the name of its variant, as in `variant of light = Off`. |
| `AU5102` | The solver gave up before deciding. Raise `--timeout`, or add a `requires`, `invariant`, or `assert` that narrows the case. |
| `AU5103` | No solver could be started. |
| `AU5104` | The check is not modeled: it reads the result of a step the verifier does not model yet, such as `text.split(",")`, a nested comprehension, a `sum(xs)` its bounds do not settle, or floating-point `**`. The message names the step and its line. There is no counterexample, because the verifier does not know what the step returns. The check is not proved, and it stays a runtime check. |
| `AU5120` | The `requires` clauses and class invariants a function assumes on entry can never hold together, as in `requires x > 0 and x < 0`. No call can meet them, so every check in the function would pass for nothing, and the function does not count as proved. |
| `AU5122` | A function marked `@verified` has a check that is not proved. See [Functions That Must Verify](#functions-that-must-verify). |
| `AU5123` | With `--cross-check`, the first solver proved the check and the second solver found inputs that break it; or with `--engine check`, the built-in proof engine proved it and the solver found such inputs. One of them is wrong, so the check counts as undecided. See [Cross-Checking With a Second Solver](#cross-checking-with-a-second-solver) and [The Built-in Proof Engine](#the-built-in-proof-engine). |
| `AU5150` | The function is a `todo` stub. See [Stubs](#stubs). |
| `AU5151` | A build, run or test stopped because a function fails the package's level. See [Verification in Every Build](#verification-in-every-build). |
| `AU5152` | A build found no solver; only the built-in proof engine proved checks. |
| `AU5153` | Verification was skipped by `--no-verify` or `[verify] level = "off"`. |
| `AU5154` | A program with inline assembly was built without verification. |
| `AU5165` | A warning with `--stability`: the proof of a check depends on solver luck. See [Proof Stability](#proof-stability). |
| `AU5170` to `AU5173` | A spec lint: the contract says too little. See [Spec Lints](#spec-lints). |
| `AU5174` | An example contradicts the contract. See [Examples](#examples). |

A failure is reported only when the program can reach it. In this function
the verifier does not model `split`, so it cannot tell that the result has
at least one part, and it says so instead of inventing an input:

```text
error[AU5104]: cannot check `ensures` clause `result >= 1`: it depends on `split` at line 3, which the verifier does not model
```

A check beside such a step that does not read its result is still proved or
refuted as usual.

A check that fails to prove is not always a bug: the verifier may lack a
fact that holds. Add it as a `requires` on the function, an `invariant` on
the loop, or an `ensures` on the callee, and the verifier proves the fact
where it is stated and uses it where it is needed.

A check in a copy the compiler makes of a function is reported under the
function's own name, at the place it is written. The compiler makes such
copies for a generic function and for a function that receives a generator
as an argument.

### Function Statuses

Every function `aura verify` covers gets one of four statuses. No check is
skipped in silence: each one is proved, stays a runtime check, sits in a
trusted body, or fails its function.

| Status | Meaning | At run time |
| --- | --- | --- |
| proved | Every check and contract clause of the function is proved. | `aura build` leaves its proved checks out. |
| runtime-checked | An implicit check (overflow, division, list index, `dict` key, `min` or `max` of an empty collection) is not proved or depends on a step the verifier does not model, or the body is a [`todo` stub](#stubs). Also a `requires` of a standard library function, an `Array` or `tensor` bounds or shape rule, or a [wait](#waits), that a call does not prove: the library checks it when the call runs. See [Library Contracts](/manual/library-contracts). Also the `requires` of a decorated function where its decorators receive the body, which the body checks when it runs. Also the class invariants of [objects inside a value](#what-it-proves) that a function value or a trait object takes. | Those checks stop a run that breaks them. |
| trusted | The function is marked [`@trusted("reason")`](#trusted-functions). Its body is not proved. | Its contract is checked on entry and return. |
| failed | A written check is not proved: an `ensures`, `requires` at a call of your own code, `assert`, loop `invariant`, `decreases`, or class invariant failed, is not modeled, or is undecided. Also a contract that can never hold, a check the solvers of a cross-check disagree about, and a [`@verified`](#functions-that-must-verify) function with any check that is not proved. | The checks stay, and a run that breaks one stops. |

`aura verify --report` prints a table of the statuses before the summary,
with the proved share of each function's checks, then the proved share of
the file's functions:

```text
function  status           checks proved
clamp     proved           1 of 1
add       runtime-checked  0 of 1
later     trusted          not checked  (trusted: reads the host clock)
stub      runtime-checked  0 of 1
main      proved           1 of 1
open checks (`aura verify --explain <id>` tells more):
  AV3d7d1d6e0239  line 8  overflow in `add`: strengthen-requires
  AV1f0c2e9a5b47  line 15  todo in `stub`: write-body
proved share: 2 of 5 functions proved (40%)
```

Each check that is not proved is listed under the table with its id, its
line, its kind, and the [fix category](#explaining-a-check) that most likely
closes it.

A package run ends with the counts of the whole package and its proved
share, as in `functions: 3 proved, 1 runtime-checked, 0 trusted, 0 failed;
3 of 4 functions proved (75%)`.

### Explaining a Check

Every check has an id, such as `AV47822d74045b`. It is made from the
function, the kind and message of the check, and which of the function's
checks of that kind and message it is, so it stays the same when lines
above the check move. `aura verify --explain <id>` prints what is known of
one check:

```text
AV47822d74045b: ensures in `step` at step.au:2:13
  ensures result >= 0
  `ensures` clause `result >= 0`
status: failed
counterexample:
  x = -1
path to the failure:
  line 3: false  if x > 10:
fix (strengthen-requires): add a `requires` that rules out the counterexample's inputs, or fix the code if those inputs are valid
```

The path lists each branch the failing run reaches, once per line, and
whether its condition held. The fix category is read off the kind of the
check and the values its goal depends on. It is a guide, not a proof that
the change is enough:

| Category | When | What to try |
| --- | --- | --- |
| `strengthen-requires` | The inputs of the counterexample reach the failure. | Add a `requires` that rules them out, or fix the code. |
| `add-loop-invariant` | The check reads a value a loop changes, or is a loop `invariant` or `decreases`. | State what the loop keeps true in an `invariant`. |
| `strengthen-callee-ensures` | The check reads what a call returns or writes. JSON names the `callee`. | Strengthen the callee's `ensures`. |
| `establish-callee-requires` | A callee's `requires` is not met at a call. | Establish it before the call, or require it of the callers. |
| `fix-contract` | The `requires` clauses and invariants can never hold together. | Fix the clauses that contradict each other. |
| `not-modeled` | The check depends on a step the verifier does not model. | Restate the code, keep the runtime check, or mark the function `@trusted`. |
| `split-or-narrow` | The solver did not decide within its limit. | Add an `assert` that splits the case or a `requires` that narrows it. |
| `write-body` | The function is a `todo` stub. | Write the body. |

With `--format json`, `--explain` prints `{"schema_version": 2, "path": ...,
"obligation": ...}` with the check's entry from the report. An id that no
check has exits with status 2. In a package run `--explain` searches every
module.

### Trusted Functions

`@trusted("reason")` above a function or method says that its body is not
proved, and why. The verifier does not check the body. Callers are still
verified against the function's contract, and that contract stays a runtime
check on entry and return, so a trusted body that breaks its `ensures`
stops the run instead of misleading its callers.
A lambda written in a trusted function, and one a generator expression there
becomes, shares the function's trust: its body is not checked either.

```aura
import time

@trusted("the host clock is not modeled; it reads after 1970")
def now_seconds() -> int64:
    ensures result >= 0
    return time.now().unix()

def main():
    print(now_seconds() >= 0)
```

Write a reason a reader can check, such as the step the verifier does not
model or the outside system the body relies on. The reason must be a string
literal that is not empty. `aura build` removes no check of a
trusted body, and when a trusted body holds a check that a build would
remove even unproved, such as a `lemma def` call's `requires`, it keeps
every check of the program. A `spec def` takes no marker, and a `lemma def`
cannot be trusted, since that would make it an axiom.

### Stubs

A `todo` line stands in for a body that is not written yet. The function
checks with its contract, callers are verified against that contract right
away, and a run that reaches the `todo` stops with `AU4001`:

```aura
def parse_port(text: str) -> int64:
    requires len(text) > 0
    ensures 0 <= result and result < 65536
    todo

def main():
    print("not run yet")
```

`aura verify` reports `AU5150` at the stub, and the function is
runtime-checked until the body is written. A `todo` can also end one branch
of a body. A function marked `@verified` that holds a `todo` fails.

## Testing Contracts

Use `aura test --contracts` to try a trusted body or exercise checks that
remain at run time. Run it on code you can safely call many times. The
calls have their usual side effects.

```bash
aura test --contracts --seed 42 --cases 32 examples/tooling/contract_examples.au
```

For `clamp(x, low, high)`, the runner discards a call if `low > high`.
A failure inside `clamp`, including a bad call to another function, fails
the test. The report shows the first failing arguments for each function.
Repeat the command with the same seed to repeat the search.

With no paths, the command searches `src/`. It verifies the original code
at the package level before running the calls. It checks trusted and
runtime-checked functions first. The runner writes a temporary module
beside the source, so the directory must be writable.

| Option | Meaning | Default |
| --- | --- | --- |
| `--seed N` | Seed for the input search | `0` |
| `--cases N` | Maximum accepted calls per function, 1 to 10000 | `100` |
| `--timeout ms` | Limit per generated call and input solver query | `10000` |
| `--format json` | Write one report with a `functions` array and failing `inputs` as Aura literals | Human text |

The runner calls top-level functions with integer, Boolean, float, string
or scalar list parameters. It skips methods, generic functions, proof
helpers and mutable parameters. It asks Z3 about integer and Boolean
conditions it can translate. The search tries a model, then boundaries and
seeded inputs. It tries up to four candidates per requested call and may
find fewer inputs than requested. The runner
lists `todo` stubs, unsupported signatures and searches with no accepted
inputs as skips. Passing a sample gives no proof about the other inputs.

## Verification in Every Build

`aura build`, `aura run` and `aura test` verify the program first. A
function whose written contract or `assert` is not proved stops the
command before anything is built or run:

```text
error[AU5101]: cannot prove `ensures` clause `result > 5`
 --> bad.au:3:13
  |
3 |     ensures result > 5
  |             ^
  = note: in `wrong` (ensures check)
  = note: counterexample: x = 1
error[AU5151]: verification stopped the build: 1 function has a written contract or `assert` that is not proved at level `contracts`
 --> bad.au:1:1
  |
1 | def wrong(x: int64) -> int64:
  | ^
  = note: function: `wrong` (failed)
  = note: `aura verify --report` lists each open check; prove it, mark the function `@trusted("reason")`, or pass `--no-verify` for one command
```

The step uses the [proof cache](#proof-cache), so a function that has not
changed is not solved again. The command verifies the entry file and each
module of the same package it imports. `aura test` verifies the package
modules each test file imports, but not the test file's own functions: a
test's `assert`s are what the test run checks.

**Levels.** A package sets how much must be proved in `Aura.toml`. `aura new`
writes the `strict` level:

```toml
[verify]
level = "strict"
```

A manifest without `[verify]`, and a file outside a package, use `contracts`.
A package made before `aura new` wrote the section keeps `contracts` until it
asks for more. To move one to `strict`, run `aura verify --strict` and close
the checks it lists, then set the level.

| Level | The command stops when |
| --- | --- |
| `contracts` | a function is failed: a written check is not proved. Written checks are `assert`, `requires` at a call, `ensures`, loop `invariant`, `decreases` and class invariants. This is the level without a `[verify]` section and outside a package. |
| `strict` | a function is failed or runtime-checked: every check must be proved, including overflow, division, index and key checks. A [spec lint](#spec-lints) is an error too. This is the level of a package made by `aura new`. |
| `off` | never. Each command prints `AU5153` to say verification was skipped. |

At `contracts` only the written checks are solved, so a function without
any sends no query to the solver. See [Function Statuses](#function-statuses)
for what makes a function failed or runtime-checked.

Spec lints do not run at `contracts`. At `strict` the build runs the lints
that need no solver; `aura verify` runs them all.

**Skipping once.** `--no-verify` skips the step for one command and prints
`AU5153`. Use it to run a program that is meant to trap, such as a test of a
runtime check:

```bash
aura run --no-verify traps.au
```

**Without a solver.** When no solver is found, the
[built-in proof engine](#the-built-in-proof-engine) answers alone. A check it
cannot prove stays a runtime check, and the command prints `AU5152` once and
goes on.

**Assembly.** The verifier cannot follow inline assembly. At `contracts`, a
program that holds some builds with `AU5154` and keeps its runtime checks.
At `strict` it stops with `AU4035`.

A build keeps an answer the solver gave up on in the cache too, under its
own key, so a program that stops does not wait for the same time limit on
every run. `aura verify` asks such a check again.

`--format json` writes one JSON document to standard error, so the warnings
above appear only in human output. A stopped command writes its open checks
and `AU5151` as that document.
### Examples

An `example` line sits with the `requires` and `ensures` of a function and
states one concrete call and its result:

```aura
def clamp(x: int64, low: int64, high: int64) -> int64:
    requires low <= high
    ensures low <= result and result <= high
    ensures (low <= x and x <= high) == (result == x)
    example clamp(5, 0, 10) == 5
    example clamp(-3, 0, 10) == 0
    if x < low:
        return low
    if x > high:
        return high
    return x

def main():
    print(clamp(12, 0, 10))
```

The condition is any `bool` expression. Each example is checked twice:

- `aura verify` checks it against the contracts it calls, not the body. Each
  call must meet its callee's `requires`, and the `ensures` must allow the
  stated result. `example clamp(12, 0, 10) == 11` reports `AU5174`, since no
  result the `ensures` allows is 11.
- `aura test` runs it as a test case named `file::example clamp (line 5)`.
  With no paths, `aura test` also runs the examples of the modules under
  `src/`.

An example belongs on a module-level function or a method. One in a loop or
a trait method reports `AU2157`.

### Spec Lints

A contract that says too little is easy to prove and proves little.
`aura verify` flags four kinds of weak contract in the functions it proves:

| Code | Name | Raised when |
| --- | --- | --- |
| `AU5170` | `missing-contract` | A public function has no `requires` or `ensures`, and implements no trait method that has one. `main`, `test_` functions and names that start with `__` are exempt. |
| `AU5171` | `ensures-ignores-result` | An `ensures` reads only inputs: not `result`, not a `mut` parameter, and not `self` in a method that may change it. |
| `AU5172` | `vacuous-ensures` | An `ensures` holds whatever the body does: it follows from the `requires` and the types alone. |
| `AU5173` | `unused-requires` | The function is proved, and every check stays proved with this `requires` left out. |

```text
warning[AU5172]: `ensures result >= 0 or result < 0` holds whatever the body of `double` does
```

Lints are warnings by default. `aura verify --strict` and
`aura verify --deny-warnings` each make lints errors. For a package, set
`deny_warnings = true` under `[build]` in `Aura.toml`. Use `--no-lints` to
skip lints. A lint requires a proof, so a query that runs out of time
raises none.

`@allow` above a function turns lints off for that function. Use it when a
`requires` states a domain callers must respect even though the body does
not need it:

```aura
@allow("unused-requires")
def deposit(balance: int64, amount: int64) -> int64:
    requires amount > 0
    requires 0 <= balance and balance < 1000000
    requires amount < 1000000
    ensures result == balance + amount
    return balance + amount
```

`@allow` also takes the rule names of [`aura lint`](/manual/cli-and-tooling#linting).
A lint name `@allow` does not know, or an `@allow` with no names, reports
`AU2156`.

### Checking Contracts Before Bodies

`aura spec` checks the contracts of a file or package without the bodies,
so contracts can be checked while the bodies are still `todo` stubs:

```text
$ aura spec ranges.au
spec ranges.au: 2 functions, 2 with a `todo` body; 3 of 3 examples agree with their contracts
contracts that can never hold: 0; examples the contract rules out: 0; lints: 0
```

It checks that each function's entry contract can hold, that each example
meets the `requires` it calls and agrees with the `ensures`, and runs the
spec lints except `unused-requires`, which needs a body. It fails on a
contract that can never hold, an example the contract rules out, or a lint
with `--strict`. It takes the `--solver`, `--strict`, `--no-lints` and
`--format json` options of `aura verify`.

## Verifying a Package

With one file, `aura verify` proves the functions of that file. It reads
the contracts of the modules the file imports and does not prove their
bodies. The summary says so:

```text
imported modules not checked: 1 (util); `aura verify` with no path checks every module
```

With no path, `aura verify` proves every module of the package in the
current directory. A directory, or several files, work the same way:

```bash
aura verify              # the package in the current directory
aura verify services/api # the package in that directory
aura verify src/bank.au src/ledger.au
```

A directory stands for its `src` directory when it has one. Every `.au`
file under it is verified once, as the entry of its own run. The report has
each file's diagnostics and summary line, then one line of totals:

```text
verified src/main.au: 1 of 1 checks proved in 1 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 1 proved, 0 runtime-checked, 0 trusted, 0 failed
verified src/util.au: 3 of 4 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 1 proved, 1 runtime-checked, 0 trusted, 0 failed
not proved: 1 failed, 0 not modeled, 0 undecided
verified 2 files: 4 of 5 checks proved in 3 functions; 1 failed, 0 not modeled, 0 undecided
functions: 2 proved, 1 runtime-checked, 0 trusted, 0 failed; 2 of 3 functions proved (66%)
```

A run over a package exits with status 1 when a check failed, when a file
does not compile, or when a `@verified` function has a check that is not
proved. A check
that is not modeled or undecided is reported and does not fail the run.
This differs from a run on one file, which fails unless every check is
proved. `--deny` makes those outcomes fail a package run too:

| Option | A package run also fails when |
| --- | --- |
| `--deny not-modeled` | a check is not modeled |
| `--deny undecided` | the solver could not decide a check |
| `--deny all` | any check is not proved |

`aura test --verify` runs this full package verification, every check of
every module, before it runs the tests. A failed check fails the command, and no test runs. See
[Testing](/manual/cli-and-tooling#testing).

### Functions That Must Verify

`@verified` above a function or method says that all of its checks must be
proved, including the implicit overflow, division, and index checks.

```aura
@verified
def half(x: int64) -> int64:
    requires x >= 0
    ensures result <= x
    return x // 2

def main():
    print(half(10))
```

A `@verified` function with a check that failed, is not modeled, or is
undecided reports `AU5122` at its `def`, its status is failed, and the run
fails in every mode:

```text
error[AU5122]: `@verified` function `power` has checks that are not proved
 --> src/util.au:7:1
  |
7 | public def power(x: float64) -> float64:
  | ^
  = note: checks not proved: 2; each has its own diagnostic
```

A function carries at most one marker: it is either `@verified` or
`@trusted`. Markers mix with ordinary decorators in any order, and they are
not calls, so they change nothing at run time.

A method of an `impl` block takes markers and `@allow` too. An
implementation cannot add a `requires` its trait lacks, so `@trusted` is how
such a method says that a check in its body stays at run time. A
`@property` method takes them on the lines below `@property`:

```aura
class Money:
    cents: int64

    @property
    @allow("missing-contract")
    public def doubled(self) -> int64:
        return self.cents * 2

impl Add[Money, Money] for Money:
    @trusted("cents of one ledger stay far below the int64 limit")
    def add(self, rhs: Money) -> Money:
        return Money(cents=self.cents + rhs.cents)

def main():
    total = Money(cents=1) + Money(cents=2)
    print(total.cents + total.doubled)
```

No other decorator may stand on an `impl` method.

### Options

| Option | Meaning |
| --- | --- |
| `--solver <path>` | The solver to run. The default is `AURA_SMT_SOLVER` when it is set, else `z3`, else `cvc5`, found first in the `solver` folder next to the `aura` executable and then on `PATH`. |
| `--timeout <ms>` | The time limit for each check. The default is 10000. |
| `--function <name>` | Verify only the functions whose name contains `name`. |
| `--deny <class>` | Make a package run fail on checks that are `not-modeled`, `undecided`, or `all` of both. See [Verifying a Package](#verifying-a-package). |
| `--std <module\|all>` | Verify a standard library module with an Aura part against its own contracts, in place of paths. It exits 1 when a function of the module is failed. See [Library Contracts](/manual/library-contracts). |
| `--report` | Print each function's [status](#function-statuses), the ids of the open checks, and the proved share before the summary. |
| `--explain <id>` | Print what is known of one check: its status, counterexample, the path a failing run takes, and a fix. See [Explaining a Check](#explaining-a-check). |
| `--cross-check` | Ask a second solver about every check the first one proves. See [Cross-Checking With a Second Solver](#cross-checking-with-a-second-solver). |
| `--cross-solver <path>` | The second solver of a cross-check. It turns on `--cross-check`. |
| `--stability` | Ask the solver again about each proved check with other random seeds and half the time limit, and warn about each proof that does not hold up. See [Proof Stability](#proof-stability). |
| `--engine on\|off\|check` | Whether the built-in proof engine answers checks before the solver. The default is `on`, or `AURA_PROOF_ENGINE` when it is set. See [The Built-in Proof Engine](#the-built-in-proof-engine). |
| `--no-cache` | Solve every check again, without the proof cache. |
| `--format json` | Print the report as JSON, `schema_version` 2: one entry for each check, with its stable `id`, kind, function, line, column, message, the `path` a failing run takes (each branch's `line` and whether it was `taken`), its `fix` (`category`, `hint`, and the `callee` for `strengthen-callee-ensures`, or `null` when proved), and status (`proved`, `failed`, `unknown`, `unsupported`, which is a check that is not modeled, or `disputed`, which is a check the solvers of a cross-check disagree about, with the second solver as its `detail`), a `todo` stub has status `todo`; the `detail` of a failed check is its counterexample, each input with its `name`, its `text` as the diagnostic prints it, its `type` (`int`, `bool`, `float`, or `other`), and its `value` typed as JSON, with an integer beyond 64 bits as a string), the counts `proved`, `failed`, `not_modeled`, `undecided` and `todo`, `engine_proved` (how many checks the built-in engine proved without the solver), the `must_verify` list of `@verified` functions with their count of `open` checks, `function_statuses` (each function's `name`, `line`, `column`, `status`, `marker` of `verified` or `trusted`, trusted `reason`, `checks` and `proved`), `status_counts` (functions by status), the `unchecked_modules`, `unstable` (with `--stability`, each unstable proof's check `id` and the `variants` that did not prove it), then the diagnostics. A package run prints one document with a `files` list of such reports, each with its `path`, and the `totals`, which also hold `status_counts`. A file that does not compile has an `error` in place of its report. |

### Proof Cache

`aura verify` keeps each function's results in a proof cache, under
`verify` in `AURA_CACHE_DIR` when it is set, or else in
`~/.cache/aura/verify`. A function whose checks, the facts they rely on,
the solver version, and the time limit are all unchanged is answered from
the cache without starting the solver, so verifying again after a small
edit solves only what the edit touched. The summary line says how many
functions the cache answered. A check the solver gave up on is never
cached.

On Linux and macOS the cache directory must belong to the current user, and
no other user may be able to write to it. Otherwise `aura verify` solves every check and
writes nothing. Each entry is signed with a secret kept in the cache
directory, so an entry that `aura verify` did not write there is solved
again.

### Time Limits

`--timeout` limits each check. With Z3 the limit is counted in Z3's
resource units, not in time: each millisecond of `--timeout` is 4,000
units, Z3's `:rlimit`. A unit is a step of the solver's own work, so a
check gets the same answer on a fast machine and a slow one, and on a
loaded one. Z3 also runs with fixed random seeds (`smt.random_seed` and
`sat.random_seed` are 0), so two runs of the same program on two machines
with the same Z3 version give the same report. A wall-clock limit of twice
`--timeout` stays as a backstop. A few queries, mostly over bit-vectors,
barely move Z3's resource count; those still end on the clock, so they can
be decided on a fast machine and undecided on a slow one. The proof cache key holds the units
per millisecond, so a change to it solves every check again. cvc5 keeps the
wall-clock limit.

With Z3, a check first gets one second's worth of units in
the solver process that holds the function's facts. Z3 gives up on some
checks there that it decides at once as a problem of their own. So a check
still open after that second is asked again in two fresh solver
processes, one with the problem on its own and one like the first, both
with the full limit. The first answer that decides the check wins, and the
other process stops.

Some functions hold facts the solver cannot work with, so that nearly every
check runs into the limit. After three undecided checks in a function, its
other implicit checks (overflow, division, indexes and keys) get one second
for the second attempt as well. A check the program wrote always gets the
full limit, and a `--timeout` above 10000 gives the full limit to every check.

When a function takes longer than 10 seconds, `aura verify`, `aura build` and
the other commands that verify name it on standard error, such as ``aura:
still proving `ordered` (sort.au:5) after 10 s``, and again each time the wait
has doubled. With `--format json` they print no such line.

A watchdog guards every answer. A solver that has not answered a little
over two seconds past its wall-clock limit is stopped, the check is reported as
undecided (`AU5102`), and the next check starts a fresh solver. Z3 does
not always keep to its own limit on string queries, and the watchdog keeps
such a query from stopping the run.

### The Built-in Proof Engine

Most checks are simple facts about integers, lengths and equal values:
`i + 1` stays in range because `i < len(xs)`, an index is in bounds
because of the loop condition. `aura verify` settles such checks with an
engine built into the compiler before it asks the solver. The engine
decides linear integer arithmetic, equalities between values, and reads
of lists, dicts and sets after writes. It answers in a few milliseconds,
needs no solver process, and gives the same answer on every machine: its
limits count steps, not time.

The engine only proves. A check it cannot prove goes to the solver as
before, and counterexamples still come from the solver. Quantifiers,
strings, floats, bit operations and products of two unknowns are left to
the solver. The JSON report counts the checks the engine proved as
`engine_proved`.

```bash
aura verify --engine off src/bank.au     # every check goes to the solver
aura verify --engine check src/bank.au   # the solver checks the engine
```

With `--engine check` the solver is also asked about every check the
engine proves. A check the engine proved and the solver refuted reports
`AU5123`, saying the built-in proof engine proved it, and counts as
undecided. The test suite runs the engine this way.

### Cross-Checking With a Second Solver

`--cross-check` asks a second solver about every check the first one
proves. The second solver is cvc5 when the first is Z3, and Z3 when the
first is cvc5, found on `PATH`. `--cross-solver <path>` names another one.

```bash
aura verify --cross-check src/bank.au
aura verify --cross-solver /opt/cvc5/bin/cvc5 src/bank.au
```

When the second solver finds inputs that break a proved check, the run
reports `AU5123` and the check counts as undecided:

```text
error[AU5123]: solvers disagree about integer result in range
```

One of the two solvers is wrong about such a check. A check the second
solver cannot decide in time keeps its proof. A cross-check fails a package
run on any disagreement, and it asks the second solver even for a function
the proof cache answers. Without the second solver, the run stops with
`AU5103` and names the solver it looked for.

### Proof Stability

A proof the solver finds only with luck can break when the solver is
upgraded, a fact moves, or an unrelated line changes. `--stability` finds
such proofs. It asks the solver again about each check the solver proved,
four more times: with random seeds 1, 2 and 3, and with half the time
limit. A check that any of these does not prove gets warning `AU5165`:

```bash
aura verify --stability src/geometry.au
```

```text
warning[AU5165]: the proof of `ensures` clause `result > 0` depends on solver luck
  = note: in `poly` (ensures check): proved, but not proved again with half the limit
  = help: make the proof plain with an `assert ... by`, a `calc` chain, a lemma call, or a quantifier `trigger`
```

The check stays proved, and the warning does not fail the run. A check the
built-in proof engine proves is not asked again, since its answer does not
depend on the solver. The report's summary counts the unstable proofs.
`--stability` asks Z3 only, about five times as many questions, so use it
before a release or in a nightly job rather than on every save. See
[Proof Steps](/manual/contracts#proof-steps) for the hints that make a
proof plain.

In VS Code, the Aura extension runs `aura verify` each time an Aura file
opens or is saved. Each check it cannot prove shows as a diagnostic at the
check, with the counterexample, and each line whose checks are all proved
ends with a `✓ proved` hint. The results show until the file is edited
again. Set `aura.verifyOnSave` to `false` to turn this off.

## Data Format Contracts

A caller can use the [library contracts](/manual/library-contracts) for
CSV and HTTP. For example, `http.idle_connections()` returns a count
between zero and 64, so the subtraction below cannot overflow.

```aura
import http

def pool_space() -> int64:
    ensures 0 <= result and result <= 64
    return 64 - http.idle_connections()


def main():
    print(pool_space())
```

The count is a snapshot. Another task can change it before the next call.

## What It Models

The verifier reasons about values exactly, as mathematical integers and
booleans, with each integer type's range as a check:

- integers up to 64 bits wide, `bool`, and `None`. The overflow,
  zero-divisor, and conversion checks of `int128`, `uint128`, `intsize`,
  and `uintsize` are reported as not modeled (`AU5104`)
- lists, with their lengths, and their elements when those are integers,
  `bool`, `str`, or tuples and classes of modeled values; the length of any
  other list
- a list of lists: the length of each row, and the elements of each row
  when those are integers, `bool`, or `str`. A write through a borrow of a
  row, such as `grid[r][c] = v`, changes that element of that row
- a borrowed element of a list of classes or tuples, such as `xs[i]`
  passed to a function or `xs[0].add(1)`: it reads the element, and a
  write through it changes that element of the list
- list slices `xs[a:b]`, `xs[a:]`, and `xs[:b]`: the length, each element,
  and a check that the bounds are in order and inside the list. Slices
  with a step, such as `xs[::2]`, `xs[::-1]`, and `xs[1:9:k]`, of lists and
  of `str`: the length, and of a list each element, with the step checked
  not to be zero. `reverse`,
  and `sort` and `sorted`: the result holds the same elements, and for
  integers sorted by their own order it is ordered. `k in xs` and
  `xs.contains(k)` for integers, `bool`, and `str`
- a comprehension over one list or `range`: its length and each element,
  the value its expression gives on that pass. With an `if` filter, its
  length is at most the input's, each element is one that passed the
  filter, and the elements keep their order. A loop that appends one
  element on each pass, such as `for x in xs: out.append(3 * x)`, gives
  the same facts without a loop invariant. `==` of two lists of
  integers, `bool`, or `str` compares them element by element. `min(xs)`
  and `max(xs)` of a list of integers: a bound of every element that is one
  of them
- `float32` and `float64` as IEEE-754 values, rounding each `+`, `-`, `*`,
  `/`, and `sqrt` to nearest, ties to even, with NaN, infinities, and signed
  zeros. The verifier models comparisons, `abs`, two-argument `min` and
  `max`, `to_float`, and casts between floats and integers
- `str`, as a sequence of characters: literals, `+`, `==`, `<` and the other
  comparisons, `len`, `in`, `contains`, `starts_with`, and `ends_with`
- `dict` and `set` with integer or `str` keys: which keys they hold, their
  length, and a `dict`'s values when those are integers, `bool`, or `str`;
  literals, `d[k]`, `d[k] = v`, `in`, `len`, `is_empty`, `clear`, `get`,
  `remove`, `keys`, `values`, and `items` of a `dict`, and `add`, `remove`, `discard`, and
  `clear` of a `set`, with `==` of whole collections
- `Span[T]` and `view` bindings of a list: `len`, each index against the
  span's own length, the bounds of the range where a span is made, and the
  elements, in code and in contracts. A write through a `mut` span or view
  reaches the list it views
- `Array[T]`: its element count, its `shape()`, and its elements. Each
  element read and write is an index check: the number of coordinates is
  the rank, and each coordinate is inside its dimension. A one-coordinate
  read such as `a[i]` therefore needs `requires len(a.shape()) == 1`,
  because it traps on an `Array` of any other rank. `zeros`, `full`, and
  `from_list` check their shape (rank at least 1, no negative dimension,
  an element count that fits, and for `from_list` as many elements as the
  shape holds) and give the elements. `clone`, `flatten`, `reshape`, and a
  slice along the first axis keep the elements; `+`, `-`, `*`, and `/`
  check that the shapes broadcast, the overflow of each integer element,
  and a float divisor that is not zero, and give each element where the
  shapes are equal. `transpose`, `matmul`, `dot`, comparisons, and the
  elementwise functions check their shape rules and give the result's
  shape, not its elements
- tuples, classes, enums, and unions such as `int64 | None`, field by field
- `match` statements and `match` expressions: each arm is taken where its
  pattern and guard hold, and a `match` over every variant of an enum takes
  one of its arms
- a method call on a union value: the `requires` of each member's method
  is proved where the value holds that member, and its `ensures` is assumed
  there
- in contracts, a union with one member besides `None` where that member
  is expected, as in `ensures result is None or result > 0`; `==` of
  unions; and an enum variant without a payload, as in
  `ensures result == Light.Green`. A contract cannot name a payload of a
  `Result` or of another enum, because a contract may not contain `match`
- `min(xs)` and `max(xs)` also when the list is a field, as in
  `max(self.items)`
- `len`, `abs`, `min`, and `max` of integers, list `append`, `extend`, `pop`,
  `clear`, element reads and writes, `copy`, `xs + ys`, and `[x] * n`
- module constants whose value is known before the program starts: integers
  and `bool` in contracts and code, and lists of integers in code. In a
  contract, a constant is not modeled when any parameter or local in the
  program has its name
- integer bit operations and shifts up to 64 bits. `<<` and `>>` are
  exact, with the count and lost-bits checks of the run time; `>>` keeps
  the sign. `&`, `|`, `^`, and `~` are exact, of literals and of values
  that are not literals alike
- the `wrapping_` and `saturating_` methods of integers, exactly
- integer `**` with a literal exponent up to 63, or with a literal base,
  as in `2 ** k`. A power of two values that are not literals has only
  its sign and the cases of exponent 0 and 1
- `as` casts between numbers in contracts, with the same checks as in code
- of the `math` module: `floor`, `ceil`, `trunc`, `sqrt`, `is_nan`,
  `is_inf`, `is_finite`, `isqrt`, and `factorial` exactly, each with the
  check of its argument; `gcd`, `lcm`, `comb`, and `perm` by their bounds;
  `sin` and `cos` between -1 and 1, and `exp` not below 0. The overflow of
  `lcm`, `comb`, `perm`, and `exp` is not checked
- `spec def` helpers, `old`, and `result` in contracts, and `ghost` locals.
  A recursive `spec def` is unfolded 8 levels deep for arguments that are
  not literals; a check that needs more is reported as `AU5104`
- parameters, class fields, and function results of a callable alias with
  a contract ([Callable Contracts](/manual/contracts#callable-contracts)):
  calls through them prove its `requires` and assume its `ensures`, and a
  named function passed, stored, or returned as one is proved to fit it
- `extern "C"` functions with a trusted contract: an indented block of
  `requires` and `ensures` after the signature. Each call proves the
  `requires`, and the result and `mut` arguments have the `ensures`
- task starts: `group.start(work, n)` proves `work`'s `requires` on the
  arguments the child receives, and the value of `Ready` from
  `task.result()`, `poll()`, or `result_or(...)` has `work`'s `ensures`.
  Each task's function is verified like any other
- `control.recover(f, args...)` with a named function: the call proves
  `f`'s `requires`, and the result is `Ok` with a value that has `f`'s
  `ensures`, or `Err` with a trap whose contents are not modeled. The
  verifier never assumes the call
  returns `Ok`, since even a call free of checks can run out of stack. The
  caller's own values are unchanged on both paths
- shared state protected by a [mutex](/manual/concurrency) or sent through
  a `Queue`. Give the payload class an `invariant`. Restore it before
  releasing the lock or sending the value. The next holder or recipient
  can use the invariant. Each acquisition or receive starts with a fresh
  value, since another task may have written it
- the shapes of `tensor.Tensor` values, not their elements: `shape()` and
  `len()` in code and in contracts. `zeros`, `full`, `rand`, `randn`, and
  `from_array` make a tensor of the given shape. `matmul` checks the
  `Array.matmul` shape rules, elementwise operators and comparisons check
  that the shapes broadcast, `reshape` with a literal shape checks the
  element count, `sum`, `min`, `max`, and `mean` along an axis check the
  axis, and `item()` checks that there is one element; each gives the
  result's shape. `transpose`, `flatten`, `scalar`, and the elementwise
  functions such as `relu` keep or rearrange the shape. A matrix product
  of parameters needs their ranks, as in
  `requires len(a.shape()) == 2 and len(b.shape()) == 2 and a.shape()[1] == b.shape()[0]`.
  Combine shape constraints with [metadata contracts](/manual/tensors#metadata-contracts).
  For example, `requires a.device().name() == b.device().name()` puts
  both operands on the same device. Use `ensures result.dtype() == "float32"`
  to state the result's element type
- calls through a function value that names one function, such as
  `g = inc` then `g(5)`: the call proves `inc`'s `requires` and assumes its
  `ensures`
- lambdas, local `def`s, and bound methods such as `f = account.add`,
  called in the function that makes them, directly or through a local:
  the body runs at each call, on the arguments and on what the closure
  captured. A capture by value has the value it had where the closure was
  made. A capture by reference (`[mut total]`, `[values]`) is read at the
  call and written back after it. State the closure owns and changes,
  such as a counter it captured by value, carries from one call to the
  next. Each check in the body is made at the call and reported in the
  calling function. A local `def` cannot state `requires` or `ensures`,
  and an `assert` at its top is checked against the arguments of every
  call. A call of a bound method proves the method's `requires` and
  assumes its `ensures`. A closure that is only called this way is not
  verified on its own, where its captured values would be unknown
- quantifiers: `forall(x in xs, condition)`, `exists(...)`, and
  `all([... for ...])` or `any(...)`, with any number of `for` clauses, each
  over a `range`, a modeled list, a `set`, the `keys()` of a `dict`, or
  `enumerate` or `zip` of modeled lists,
  with tuple targets and `if` filters, nested, in any contract, `assert`, or
  loop `invariant`. Each position `enumerate(xs, start)` counts must fit an
  `int64`
- the error path of `try`: the function returns there, so its `ensures`,
  the invariants of its `mut` parameters, and the invariant of `self` are
  proved on that path too

Anything else is a value the verifier knows nothing about: a `dict` or
`set` of other keys, the result of float `//`, `%`, and `**`, the result of most library calls, such as
`str.split`, and what a call returns through a function value the verifier cannot
follow, such as one passed as an argument, stored in a collection, or
chosen on different paths. Such a value's `requires` is reported as
`AU5104` where it leaves the function, and stays checked when it is
called. A check that reads one of them is reported as not modeled
(`AU5104`, naming the step), never as a failure with a counterexample.

Of closures, these are not modeled:

- a closure that leaves the function that makes it: passed as an
  argument, returned, stored in a field or a collection, or captured by
  another closure. Its body is verified on its own, for any captured
  value. A local it captured by reference is unknown after every call
- a recursive call of a local `def`, which has no contract to state what
  it returns
- a closure with state of its own called in a loop, and a closure that
  captured a view a function returned
- what the decorators of a decorated function do. The decorated name
  keeps the function's contract: a call of it proves the `requires` and
  assumes the `ensures`, and a run checks both around whatever the
  decorators do. The name itself is `trusted`, the body is reported as
  `name (body)` and verified against the same contract, and the call the
  decorators make into the body is reported as `name (decorators)`, whose
  `requires` stays a run-time check (`AU5104`)

A loop that builds a list proves what it builds with a quantified
invariant:

```aura
def squares(n: int64) -> list[int64]:
    requires 0 <= n and n <= 1000
    ensures len(result) == n
    ensures forall(i in range(n), result[i] == i * i)
    mut out: list[int64] = []
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n
        invariant len(out) == i
        invariant forall(j in range(i), out[j] == j * j)
        out.append(i * i)
        i += 1
    return out
```

A `for` loop over a `range(...)` call can say the same with less: its
invariants also hold when the range runs out, with the target at the end,
so `len(out) == i` gives `len(out) == n` after `for i in range(n)`.

A dictionary read proves its key is there from what the code and contracts
say about it:

```aura
def price(prices: dict[str, int64], item: str) -> int64:
    requires item in prices
    requires all([prices[k] >= 0 for k in prices.keys()])
    ensures result >= 0
    return prices[item]
```

A float contract is about IEEE-754 values, so `x == x` fails for NaN, and a
contract that needs `x / y` to be a number says so, as `requires y > 0.0`
does about the divisor.

Use `math.is_finite` to rule out both infinities and NaN.
A pair of finite lower and upper bounds also rules them out.
For example, this contract bounds a product even when either input is negative.

```aura
import math

def scale(x: float32, y: float32) -> float32:
    requires x >= -3.0 and x <= 3.0
    requires y >= -4.0 and y <= 4.0
    ensures result >= -12.0 and result <= 12.0
    ensures math.is_finite(result as float64)
    return x * y
```

An exact float division or square root is slow for the solver, so a check
that reads one is first tried with what is known about the rounded result:
its sign, when it is NaN, zero, or infinite, how its size compares with its
operands and with `1.0`, and its bounds when its operands lie between
literals of the function. A check that follows from those is proved at once:

```aura
def ratio(x: float64, y: float64) -> float64:
    requires 0.0 <= x and x <= 100.0
    requires 1.0 <= y and y <= 10.0
    ensures 0.0 <= result and result <= x
    return x / y

def root(x: float64) -> float64:
    requires 1.0 <= x and x <= 100.0
    ensures 1.0 <= result and result <= 10.0
    return x.sqrt()
```

A check those facts do not prove is then tried with sample values for the
function's `float32` and `float64` parameters. The samples lie between the
float literals the function names, and only samples the `requires` clauses
allow are used. With its inputs known, the check is plain arithmetic, so a
claim that many inputs break fails at once with one of them as the
counterexample:

```aura
def round_trip(a: float64) -> float64:
    requires 1.0 <= a and a <= 1000.0
    ensures result == a
    return a / 3.0 * 3.0
```

`aura verify` reports `AU5101` here with an input such as
`a = 491.9299361266708`. Samples cannot prove a check, and they do not
cover floats inside a list or a class field.

Any other check is asked of the exact problem, which also finds the
counterexample of one that fails. One the solver cannot finish in time is
reported as `AU5102`; a contract that bounds the operands by literals often
turns it into one the first query proves.

A quantifier over a `str`, or over a list of other elements, is reported as
`AU5104`. See the
[verification design](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/23-verification-design-checkpoint.md).

### Waits

A `Duration` counts nanoseconds. `Duration.ms(n)`, `Duration.seconds(n)` and
`Duration.minutes(n)` accept any `int64`, and a negative result is a valid
value. A wait needs one from 0 to 292 years, the longest every host timer
holds, so `aura verify` checks that at the wait:

```aura
def pause(wait: Duration):
    requires 0ms <= wait and wait <= 10s
    sleep(wait)

def main():
    pause(Duration.ms(5))
```

- `sleep`, a `Duration` source of `select`, and the `timeout` of `wait_any`,
  `wait_all` and the `Queue` and `Task` methods each get this check.
- `control.retry` gets it for `initial_backoff`, and a check that
  `max_attempts` is at least 1.
- A timeout of a network, file or process call has no check, since that call
  returns an error for a bad timeout.
- Comparisons and `+`, `-`, `*` and `//` on durations are exact, in code and
  in contracts. The arithmetic is checked for a zero divisor and for a result
  outside the 128-bit range. Those checks stay in the program even with
  `--remove-proved-checks`.

## What It Does Not Model

The verifier treats each of these as a value it knows nothing about, or knows
only part of. A check that fails only because of such a value is reported as
`AU5104`, naming the step and its line, instead of as a failure with a
counterexample the program cannot produce. State the fact the check needs as
an `ensures` on a helper function, or as a `requires` on the function that
relies on it.

| Feature | What the verifier knows |
| --- | --- |
| A comprehension with more than one `for`, and `sum` of a literal list | Nothing about the result. A comprehension with one `for` is modeled: its length and each element. `sum`, and a loop that adds to a total, give bounds from what each item adds, and the exact total of a list of up to 16 items. |
| `sorted` and `list.sort` with `key=`, `list.sort` with `compare=`, or on `str`, `float` and `Ord` elements | The length and the elements, not their order. Plain `int` lists are known to be in order. |
| A change to a `dict` value through a borrow, such as `d[k].append(x)` | Nothing about the changed value. Reading, storing, and replacing a value that is a list or an object are modeled, and a value keeps its class invariant. |
| Bit operations on `int128` and `uint128` | Bounds only. On other widths, `&`, `\|`, `^`, `~`, `<<`, and `>>` are exact. |
| `str` methods `trim`, `replace`, `to_lower`, `to_upper`, `count`, and the digits of an integer in an f-string | Bounds on the length only. `split`, `find`, indexing, slicing, `strip_prefix`, `strip_suffix`, and `split_once` are exact. |
| Lambdas and local `def` functions that escape, or are called in a loop while they keep state | Each body is verified with its captured values unknown, and a caller learns nothing about the result. One called where it is made is followed into its body with the values it captured. One passed where a [callable alias](/manual/contracts#callable-contracts) with a contract is expected is checked against that contract when it captures only values it never changes. A local `def` with its own [contract](/manual/contracts#local-functions) is called through it. |
| Decorated functions | What the decorators do. Callers prove the `requires` and assume the `ensures`, which a run checks around the decorators. The decorators' call into the body has its `requires` reported as `AU5104` and checked at run time. |
| Generator functions | A `for` loop learns the generator's `ensures` for each item only when the loop's generator comes straight from a call. The body is verified with the generator's `requires` known. |
| `control.recover` of a lambda, and the contents of the trap in `Err` | Nothing. Recovering a named function gives `Ok` with its `ensures`, or `Err`. |
| Task scheduling, queue order and shared reads | A lock protects facts until release. A payload invariant can survive a handoff. The verifier does not predict which value a receive returns. Atomic, `sync.Map`, `cancelled()` and `mem` reads can change each time. |
| Float `//`, `%` and `**` | The result is unknown. Bounds on the inputs alone do not establish a bound on that result. |
| The elements of `Array` `transpose`, `matmul`, `dot`, comparisons, and elementwise functions, and slices along later axes | The result's shape only. A quantifier over `Array` elements in a contract, such as `forall(i in range(n), a[i] >= 0)`, is checked at run time only: state each element, or use a `list`. |
| `tensor` values, and tensor operations such as `permute`, `slice`, `cat`, `where`, and `softmax` | The numbers are not modeled. Shapes are: `matmul`, elementwise operators with broadcasting, `reshape`, `transpose`, reductions along an axis, and `item` check their shape rules and give the result's shape. The verifier tracks [dtype and device](/manual/tensors#metadata-contracts) for supported operations. It cannot prove a GPU is available. |
| Library calls, such as `json`, `io`, `regex`, and `time` | Nothing about the result, unless the function has a [library contract](/manual/library-contracts). Calls of `random.secure_int`, `random.secure_bytes`, and functions of `numbers`, `collections`, `simd`, and the prelude get their `ensures`. The integer vector operators `+`, `-`, `*` and unary `-` of `simd.I64x2` and `simd.I64x4` give each lane's exact value and check every lane for overflow, like a scalar `+`. |
| Recursive spec functions | Unfolded eight levels deep. A check that needs more is reported as `AU5104`. |

A `requires` clause that no input can meet, such as
`requires x > 0 and x < 0`, is reported as `AU5120`, since every check in
the function would hold for no reason.

## Trust

A check counts as proved only when the solver, or the built-in proof
engine, shows that no input breaks it. `aura verify` itself removes nothing: every check stays in the program.

`aura build` leaves out the checks that the verifier proves can never fail,
and prints how many of each kind it removed:

```text
aura: 7 checks proved and removed (1 bounds, 4 arithmetic, 2 assertion)
```

It removes:

- the list bounds checks of element reads, element borrows
  (`view x = xs[i]`), and writes of a number or `bool` (`xs[i] = v`), when
  the index is proved to be in range and not negative, since an unchecked
  access does not count from the end of the list
- the overflow and zero-divisor checks of integer `+`, `-`, `*`, `//`, `%`,
  `/`, and negation
- `assert`s, and the `ensures`, loop `invariant`, and `decreases` checks

This covers every source module of the program, dependencies included, but
not the standard library or the body of a `@trusted` function.

Removing an `assert` or a clause removes the stop on failure, not the work of
its condition. The program still computes a proved `forall`, class invariant,
`old(...)` copy or `spec def` call unless LLVM finds that the result is unused
and drops it. A `forall` over a list can cost as much as in a build that keeps
the check, so avoid one in a function that runs in a hot loop.

A check goes only when it is proved on every path that reaches it. A
function's `requires` stays checked on entry, since a caller the verifier
does not see may break it. `aura run`, `aura test` and `aura bench` keep
every check.

| Build | Checks removed |
| --- | --- |
| `aura build`, also with `--lib` or `--target` | Those proved within a short limit. |
| `aura build --keep-proved-checks` | None. |
| `aura build --dev` or `aura build --debug` | None. |
| `aura build --no-verify`, or level `off` | None, since nothing was verified. |
| `aura build --freestanding` | None, since no verification runs before it. |
| Any of these but `--dev` and `--debug`, with `--remove-proved-checks` | Those proved within the limit of `aura verify`. |

A plain build spends little time on a hard check. The solver gets about a
second for each one, and after three checks of a function run out of time,
only the [built-in engine](#the-built-in-proof-engine) answers for the rest
of that function. A check with no answer stays in the program. The limit
counts solver steps, and answers go into the [proof cache](#proof-cache), so
the next build does not ask again. A check that no run makes, such as a class
invariant at a function boundary, gets the full limit of `aura verify`, since
one of these left open keeps every check in the program. `--remove-proved-checks` waits as long as
`aura verify` does, which can remove more checks and take minutes. It needs a
solver.

Removing a check moves the verifier and the solver into what the program
trusts: a wrong proof would turn a trap into an out-of-bounds read, a
wrapped integer, or a broken contract.
[Differential tests](#comparing-check-removal) compare builds with and
without the checks. Pass `--keep-proved-checks` when a program should not
rely on proofs at run time. [What Proofs Trust](/manual/trust) lists every
trusted part and the known gaps.

An assembly template can change registers and memory outside the verifier's
model. When an entry file or an imported module contains `asm` or
`module_asm`, verification reports `AU4035` at the assembly. The
`pure` option is a promise to the optimizer and supplies no proof of the
template's result. A freestanding build with `--remove-proved-checks`
keeps the runtime checks when its program contains assembly. Put the logic
you want to prove in a module you can verify on its own.

Use `aura verify --freestanding --target <name> file.au` to check a
freestanding function with a placement or inlining attribute. Its section,
alignment and inlining policy provide no assumptions about its values.

A contract on an `extern "C"` function is the other boundary a proof relies on
without reading its body. The verifier cannot read C, so it proves each
`requires` at the call and assumes each `ensures` after it:

```aura fragment
extern "C" def clamp_index(i: int64, n: int64) -> int64:
    requires n > 0
    ensures 0 <= result and result < n
```

At run time, the program checks both clauses around the foreign call and keeps
those checks in every build. A wrong `ensures` still misleads
static proofs that rely on it, so keep such a contract to what the C function
guarantees.

## Comparing Check Removal

Run a fixed sample from the repository root to compare check removal
with a checked build and the MIR interpreter. Install LLVM and Z3 as
described in `CONTRIBUTING.md` first.

```bash
cargo build --locked -p aura -p aura-runtime
python3 scripts/proved-check-diff.py --sample
```

The checked build passes `--keep-proved-checks` and the other one passes
`--remove-proved-checks`, which removes every check a plain build can and
more. Omit `--sample` to scan the run-pass fixtures and examples. Both runs
include generated programs that exercise integer boundaries. Use
`--aura PATH` to select another compiler and `--report PATH` to change
the output file from `proved-check-diff.jsonl`.

Each line contains one JSON object. A difference names the program and the
run that differs from the checked native build. The comparison uses
each byte of standard output, the exit status and the runtime trap
code. The report lists skipped files separately. A fixture needs at least
one proved check. A failed function stops the default build, so its file
cannot enter the comparison.
