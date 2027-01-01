# Diagnostics

Use `aura check` to find independent errors and warnings in one pass.
Use `--format json` to read the report from a tool or an agent.

```bash
aura check app.au
aura check --format json --max-errors 100 app.au
aura check --fix app.au
```

`check`, `run` and `build` report source diagnostics in file and position
order. They report up to 50 errors by default. Pass a positive integer to
`--max-errors` to change that limit. Warnings let the command proceed unless
you [deny them](#warnings). Source errors stop verification, execution and
code generation.

## Independent Errors

After a syntax error, the parser looks for the next statement or block it
can read. The checker skips errors that depend on a failed expression.

```aura check-fail:AU2001
def main():
    total = missing
    print(total)
    print(other)
```

The two unknown names, `missing` and `other`, each cause `AU2001`. The use
of `total` adds no error. Define the two missing names and check again.
Repairing a declaration can reveal more errors in code that depends on it.

Runtime traps stop execution at the failing operation. See
[Runtime Traps And Backtraces](#runtime-traps-and-backtraces).

A typed library failure is ordinary program data, not a diagnostic. This
covers `Result.Err`, a `None` member of a `T | None` result, `Lookup.Missing`,
`Poll.Unavailable`, a timeout, cancellation, and an `io.Error` value.

Aura has no builtin `Option` type and no `T?` type suffix. Unless the program
declares its own `Option`, these spellings get only the ordinary diagnostics
below. Nothing else recognizes them.

- `Option[T]` in a type position reports `AU2001` ``unknown type `Option` ``.
- `Option.Some` and `Option.None` report the ordinary `AU2001` unknown name.
- A `?` after a type reports the ordinary `AU1101` unexpected-token error.

## Stable Diagnostic Codes

Every diagnostic has a stable code of the form `AU####`. The first digits name
the phase that owns the failure.

| Band | Phase |
| --- | --- |
| `AU10xx` | lexical analysis |
| `AU11xx` | parsing |
| `AU20xx` | names and types |
| `AU22xx` | source warnings |
| `AU30xx` | ownership, loans, and transfer |
| `AU31xx` | WebAssembly target checks |
| `AU40xx` | runtime-checked traps |
| `AU41xx` | blocking foreign declarations and WebAssembly toolchain |
| `AU50xx` | unused bindings |

`aura lint` warnings use `AU2271` to `AU2289`, plus the compiler warnings
`AU2200`, `AU2201`, and `AU5001`, which `aura lint` reports under the same
codes. Lint settings and REPL input
errors use `AU1230` to `AU1239`.

The registry is append-only:

- A published code MUST NOT be reused, renumbered, or silently reassigned to a
  different diagnostic category.
- An obsolete code keeps its number as a reserved number.
- A new category receives a new number.
- Message wording and attached guidance may become more specific under the
  same code, as long as the failure category is unchanged.

The tables below give each code's meaning, its usual causes, and the usual
fix. The paragraphs after each table give the precise rules.

### Lexical And Syntax Codes

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU1001` | invalid lexical input | An unexpected, mismatched, or unclosed delimiter. A malformed or unterminated string. | Close or remove the delimiter the diagnostic labels. Correct the string literal. |
| `AU1002` | invalid f-string delimiter | A raw or triple-quoted f-string prefix. A single-quoted f-string. | Use the supported f-string form the guidance names. |
| `AU1101` | invalid syntax | Malformed syntax, including a `?` after a type, `mut` or `own` in a comprehension clause, a malformed format specification, or malformed extern syntax. | Rewrite the source in the form the message describes. |
| `AU1230` | invalid lint settings | An unknown rule name after `--allow`, `--warn`, or `--deny`, or a `[lint]` table in `Aura.toml` with an unknown key or rule name. | Use a rule name or code from `aura lint --rules`, `all`, or `warnings`. See [Choosing Levels](/manual/cli-and-tooling#choosing-levels). |
| `AU1231` | invalid REPL input | A REPL command the REPL does not know, such as `:frobnicate`. | Type `:help` for the commands. See [REPL](/manual/cli-and-tooling#repl). |

`AU1001` owns source-delimiter pairing:

- An unexpected closer is the primary location.
- A mismatched closer names the expected kind and labels its opener as related
  information.
- End of file with an unclosed delimiter reports the expected closer and labels
  the opener.

Analysis JSON and the Language Server Protocol (LSP) bridge preserve these
locations and labels.

String and format-specification diagnostics are described under
[String And Format Diagnostics](#string-and-format-diagnostics).

### Name And Type Codes

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU2001` | name resolution | An unknown name or an unknown type. | Declare or import the name, or correct its spelling. |
| `AU2002` | type mismatch | A value of the wrong type, a callback with the wrong contract, a type without the ordering an operation needs, or a format specification that does not fit its value. | Make the value's type match the type the position requires. |
| `AU2003` | unsupported operator | An operator the operand types do not define, including ordering or arithmetic on a union. | Use an operator the operand types define. |
| `AU2004` | argument binding | Arguments that do not bind to the callee's parameters. | Match the call to the callee's parameter list. |
| `AU2005` | unsupported syntax or feature | Python-shaped source, a generator expression that is not a call's only argument, slice assignment to a list or `str`, a decorator inside a function body, or a reserved FFI contract. | Use the Aura form the message names. |
| `AU2006` | builtin method collision | A trait method whose name shadows a builtin member of its target. | Rename the trait method. |
| `AU2007` | builtin function redefinition | A module-level function named after a builtin function. | Rename the function. |
| `AU2008` | equality unavailable | `==`, `!=`, or an equality-based collection operation on a type without equality. | Use a type that defines equality, or avoid the equality-based operation. |
| `AU2010` | union member or context | A value that is not a direct member of the expected union, or a union without enough context. | Supply a direct member or the missing type context. |
| `AU2011` | ambiguous union injection | A literal that more than one union member accepts. | Make the intended member explicit. |
| `AU2012` | cyclic type alias | A transparent alias that refers back to itself. | Break the cycle. |
| `AU2013` | type arm coverage | Missing, duplicate, unreachable, or nonmember union type arms. A trait object match with no final `case _:`, or with an arm for a type that does not implement the trait. | Add the missing arms and remove the others. |
| `AU2014` | invalidated narrowing | A member use after the `None` test that narrowed the place stopped applying. | Test the current value again. |
| `AU2015` | callable contract mismatch | A callable whose complete contract differs from the one its destination requires. | Match the contract, or restrict it with an explicit adapter or constructor. |
| `AU2016` | initializer declaration | An `__init__` without a bare `self` receiver, with its own type parameters, with a result other than `None`, with `return value`, or declared in a trait. | Write `def __init__(self, ...)` with no result, and move fallible construction into a named factory. |
| `AU2017` | context manager protocol | A `with` item that is not a context manager, a manager method of the wrong shape, or an exit `Result` the enclosing function cannot return. | Declare `__exit__(mut self)` with a valid result, or return a compatible `Result` from the enclosing function. |
| `AU2018` | unused result | An expression statement whose value is a `Result`. | Handle it with `try` or `match`, or discard it on purpose with `_ = expression`. |
| `AU2019` | task group outside `with` | A `TaskGroup()` call that is not the item of a `with` statement. | Write `with group = TaskGroup():`, and pass the group to helpers as `mut TaskGroup`. |
| `AU2040` | invalid class pattern | A class pattern with a positional, unknown, private, repeated, or method field, a class that does not match the scrutinee, a tested field whose type differs between the union specializations the pattern matches, or a `match mut` class pattern. | Name stored fields visible here, once each, as `field=pattern`. Select one specialization with a type pattern such as `case Box[int64] as box:`. |
| `AU2041` | invalid rest pattern or target | A `*` rest element outside a tuple or sequence, a second rest element, too few positions for the fixed elements, a `*name` that covers no positions, or a sequence pattern in `match mut` or `match own`. | Keep one rest element per tuple or sequence, and use `*_` when it may cover nothing. |
| `AU2042` | invalid docstring or documentation limit | A triple-quoted string in a class, enum, trait, or `impl` body outside a documentation position, or documentation over a size limit. | Move the string to the first slot or directly after a field, or shorten the documentation. |
| `AU2043` | invalid Display implementation | A `Display` implementation for a type the module does not declare, a builtin, tuple, or union, a partial or bounded generic target, an overlap, or a mismatched `display` method. | Implement `def display(self) -> str` once, in the module that declares the type, for every specialization. |
| `AU2044` | invalid property declaration | An `@property` getter outside a class, with a receiver other than `self`, with parameters, type parameters, a `None` or view result, or a name that collides with a field. | Declare `def name(self) -> Type:` in the class body. |
| `AU2045` | invalid property use | Assignment or compound assignment to a getter without a setter, or using a property as a `mut` argument or receiver, `match mut` scrutinee, view, or callable. | Read the property without parentheses, or bind it to a local and change the local. |
| `AU2046` | invalid derived implementation | A bodyless `impl` for a trait other than `Eq`, `Hash`, `Ord`, `Display`, `json.Codec`, and `tensor.Module`, for a type from another module, a specialized generic target, or a class with `__init__`. Also a positional enum payload, a field type with no JSON form, a union whose members a decoder cannot tell apart, or a field type with no hash or order. | Write the implementation by hand, or change the field to a supported type. See [Derived Implementations](/manual/generics-and-traits#derived-implementations) and [Derived Codecs](/manual/json#derived-codecs). |
| `AU2047` | invalid decorator | A decorator on a generic function, on `main`, on a function with a parameter default or a view result, on an initializer or a method of a generic class, or a decorator group without a function or class method definition. | Remove the decorator, or change the function so a closure can stand in for it. See [Decorators](/manual/functions#decorators). |
| `AU2048` | invalid contract clause | A clause after the body's first statement or in the wrong body (`requires` and `ensures` belong to functions, `invariant` to loops and class bodies, `decreases` to `while` loops), `decreases` on a `for` loop or twice on one loop, a condition that calls a user function or a method of a user type, a method named `__invariant__`, an `old` outside `ensures` or around something other than a parameter path, a `spec def` whose body is not one pure `return` or that is used outside a contract, `ensures` on `__init__` or on a function with a view result, an `ensures` that reads an `own` parameter, a parameter named `result` beside `ensures`, or a clause on a trait implementation method. | Put clauses first, keep conditions to reads and pure builtins, and see [Contracts](/manual/contracts). |
| `AU2050` | invalid trait object type | A bare trait name used as a type, `dyn` before a name that is not a trait, a trait with associated types after `dyn`, a wrong number of trait arguments, or an `impl` whose target is a trait object type. | Write `dyn Trait` for a value of any implementing type, or bound a type parameter, as `T: Trait`. See [Trait Objects](/manual/generics-and-traits#trait-objects). |
| `AU2051` | invalid trait object use | A call on a trait object to a method that takes no `self`, declares type parameters, or names `Self` in its signature. Also a trait object passed for a type parameter whose bound promises such a method, a method two exposed traits both declare, a `mut` argument whose type is not already the parameter's trait object type, and `value as dyn Trait` used as a `mut` receiver or a `mut` argument. | Call the method on a value whose type is known or through a type parameter. For a `mut` parameter, bind the value first, as `mut name: dyn Trait = ...`. |
| `AU2052` | not available in a freestanding build | A function that `aura check --freestanding` or `aura build --freestanding` reaches holds a value or an operation that needs the Aura runtime: text, a collection, a tuple, an enum, a closure, a trait object, `print`, `try`, `with`, a task, or a hosted builtin module. Also a program with no exported function, or two exports with one name. | Keep freestanding code to fixed-width numbers, `bool`, classes of those, and unions with `None`, and move the rest behind a function the exports do not call. See [Freestanding Builds](/manual/freestanding). |
| `AU2060` | unknown delegation field | The name after `by` does not name a field of the class. | Name the stored field that supplies the trait. |
| `AU2061` | unsatisfied delegation trait | The field type does not implement the requested trait specialization. | Implement that trait on the field type, or add the required generic bound. |
| `AU2062` | duplicate trait delegation | Two declarations delegate the same trait specialization for one class. | Keep one delegation and put the overrides in its suite. |
| `AU2063` | delegation to a view field | A view cannot supply the owned field required by a delegation. | Store the concrete owner in the class. |
| `AU2064` | invalid property setter | A setter is duplicated, lacks a matching getter, or has the wrong name, receiver, parameter, or result. | Pair it with the same-name getter and write `def name(mut self, value: T):` for a getter returning `T`. |
| `AU2065` | invalid drop hook declaration | The hook is on a Copy class or has an invalid signature or precondition. | Use `def __drop__(mut self):` in an ordinary class. |
| `AU2066` | explicit drop hook reference | A program calls or binds the automatic hook. | Let the owner release it, or put an explicit operation in another method. |
| `AU2070` | invalid build configuration | A cfg name is invalid, an option is incomplete, or a manifest value has an unsupported type. | Use an identifier and a string or boolean manifest value. |
| `AU2071` | invalid compile-time condition | A declaration guard depends on a runtime value or its result is not boolean. | Write a boolean condition over build properties or marked constants. |
| `AU2080` | invalid static storage initializer | A module cell has a runtime initializer. | Supply a literal or supported structural initializer. |
| `AU2081` | invalid fixed array type | An inline array has an invalid length or element representation. | Choose an inline type and a positive length within the size limits. |
| `AU2082` | invalid fixed array initializer | The literal or repeat length differs from the destination array. | Supply exactly the declared number of elements. |
| `AU2083` | invalid raw pointer operation | A pointer method, cast or comparison has incompatible types. | Use an eligible pointee and the method's declared operand type. |
| `AU2084` | raw pointer requires FFI permission | Code uses a typed raw pointer without the package capability. | Set `allow_ffi = true` in the package manifest to opt in. |
| `AU2085` | invalid C layout declaration | An alignment, layout modifier or bit width is invalid. | Use a supported power-of-two alignment and a width within the unsigned field type. |
| `AU2086` | invalid C layout query | A layout query names an ineligible type or field. | Use an addressable C member for `offset_of`. |
| `AU2087` | invalid atomic ordering | An atomic operation requests an incompatible order or a computed order name. | Use a supported ordering string literal for that operation. |
| `AU2088` | invalid rotation count type | A rotation count has an incompatible type. | Pass an `int64` count. |
| `AU2090` | assembly target | Assembly requires freestanding mode. | Select a freestanding target. |
| `AU2091` | assembly operand type | The register cannot hold this scalar type or width. | Match the operand type and register. |
| `AU2092` | assembly register | A register is unknown, reserved or overlaps another constraint. | Choose distinct registers supported by the target. |
| `AU2093` | assembly contract | The template, operand reference, clause or options are invalid. | Correct the assembly declaration. |
| `AU2094` | machine attribute target | A hosted declaration specifies a machine attribute. | Select a freestanding target. |
| `AU2095` | machine declaration | An attribute, signature, placement or body violates its contract. | Follow the declaration requirements in Freestanding Builds. |
| `AU2096` | interrupt convention | The interrupt target differs or the entry is used as an ordinary function. | Use the matching hardware entry convention. |
| `AU2097` | hardware operation | The selected target does not provide this mem operation. | Choose an operation provided on this target. |
| `AU2098` | program cannot be built as a C library | `aura build --lib` found no `export "C" def`, found top-level statements, found two exports with one name, found an export named like one of the library's own functions (`<name>_init`, `<name>_shutdown`, `<name>_last_error`, `<name>_free`) or beginning with `aura_`, or was given a `--name` that is not a C identifier. | Export at least one function, move top-level statements into a function, and rename the clashing export or pass another `--name`. See [C Libraries](/manual/c-libraries). |
| `AU2150` | invalid proof status marker | `@trusted` without a reason, with an empty reason, or with anything but one string literal; `@verified` with arguments; both markers, or one twice, on a function; a marker on a `spec def`; `@trusted` on a `lemma def`. | Write `@verified` or `@trusted("why the body is not proved")` once above the function. See [Function Statuses](/manual/verification#function-statuses). |
| `AU2151` | invalid verify section | The `[verify]` section of `Aura.toml` does not parse, has a key other than `level`, or names a level other than `contracts`, `strict` or `off`. | Write `level = "contracts"`, `"strict"` or `"off"`. See [Verification in Every Build](/manual/verification#verification-in-every-build). |
| `AU2152` | invalid sandbox limits | A limit of `aura run --sandbox` is not written as it should be or names a path that does not exist, the package needs `--allow-ffi`, or the `[sandbox]` section of `Aura.toml` has an unknown key or a value of the wrong type. | Fix the flag or key that the message names. See [Sandbox Module](/manual/sandbox#a-whole-program). |
| `AU2156` | invalid `@allow` line | `@allow` with no lint names, with an argument that is not a string literal, or naming a lint that does not exist. | Write `@allow("missing-contract")`, `"ensures-ignores-result"`, `"vacuous-ensures"`, `"unused-requires"`, or an `aura lint` rule name. |
| `AU2157` | misplaced `example` clause | An `example` in a loop body or a trait method. | Write the example at the top of a module-level function or method body. |
| `AU2250` | `Eq` implementation replaces `eq` | An `impl Eq` that defines `eq`. `eq` is the structural `==`. | Write `impl Eq for Type` with no body, or give the comparison another method name. |
| `AU2160` | refinement not allowed here | A `where` refinement on a local function's signature or on a field of an `extern "C"` class, which have no contract to carry it. | Write the refinement on a parameter or the result of a function, method or `extern` function, on a type alias, or on a class field, or state the condition with `assert`. See [Refinement Types](/manual/contracts#refinement-types). |
| `AU2161` | tensor shape type not allowed here | `Tensor[E, (A, B)]` inside another type, in a union, on a field or local, or on a local function's signature. | Write the shape on a parameter or the result of a function or method, or state it with a contract about `shape()`. See [Tensor Shape Types](/manual/contracts#tensor-shape-types). |
| `AU2162` | bad axis in a tensor shape type | An axis that is not a size, a name, or `_`, such as an expression. | Write each axis as a size such as `768`, a name such as `B`, or `_`. |
| `AU2230` | compare function result | A `compare=` function for `list.sort` or `sorted` that does not return `int64`. | Return a negative number when the first value sorts first, zero for a tie, and a positive number otherwise. |
| `AU2231` | sort key and compare together | A sort given both `key=` and `compare=`. | Fold the key into the comparison, or drop `compare`. |
| `AU2232` | generator expression form | A generator expression with more than one `for` clause, or one outside a function body or lambda expression body. | Write a generator function, or use an eager list comprehension. |
| `AU2233` | run-time format specification value | A format specification with replacement fields, such as `{x:>{width}}`, on a value that is not a number, `str`, or `bool`. | Use a fixed specification, or format `str(value)`. |
| `AU2999` | general compile-time rejection | A rejection that has no narrower public category. | Follow the message. |

**`AU2002` type mismatch.** List `map`, `filter`, and keyed `sort` require the
documented shared `def(T) -> ...` parameter capability. The checker does not
silently adapt a `mut` or `own` callback. The same code reports:

- a `control.retry` worker that is not exactly a zero-parameter
  `def() -> Result[T, E]`
- a `sort` element type or keyed `sort` key type without the required natural
  ordering
- a union type argument that fails a trait bound because a member lacks the
  implementation

**`AU2003` unsupported operator.** An incomparable union pair reports
``cannot compare `U` and `T`: expected the same union type or an eligible member``.
Any ordering or arithmetic operator on a union also reports `AU2003`.

**`AU2004` argument binding.** A positional argument that reaches a
keyword-only parameter reports ``parameter `x` of function `f` is keyword-only``.
A named argument aimed at a positional-only slot of a written callable type
also reports `AU2004`.

**`AU2005` unsupported syntax or feature.** Binding a trait method whose
implementation names a keyword-only parameter differently from the trait
reports `AU2005`. The bound closure exposes the trait's names and cannot yet
forward such a slot. For Python-shaped source and slices, see
[Python-Shaped Source Guidance](#python-shaped-source-guidance).

**`AU2006` builtin method collision.** The checker rejects an explicit or
inherited trait method whose name would shadow a builtin member of the
implementation's builtin target. The rule covers every builtin target:

- the runtime handles `Queue[T]`, `Task[T]`, `TaskGroup`, `random.Rng`,
  `fs.File`, and the `net` and `process` handles
- the builtin value types, such as `str`, `list[T]`, `dict[K, V]`, `set[T]`,
  `Duration`, and the scalar types

The guidance requires renaming the trait method. Backend dispatch is never
chosen by whichever implementation happens to run first.

**`AU2007` builtin function redefinition.** The checker rejects a module-level
function declaration whose name is already a builtin function name, such as
`len`, `str`, `abs`, `print`, or `select`. The builtin surface is closed, so
rename the declaration. `AU2006` covers trait methods on a builtin target.
`AU2007` covers free functions.

**`AU2008` equality unavailable.** This code reports an unmet equality
obligation. It covers direct `==` and `!=` and every collection operation that
depends on equality:

- membership
- `list.remove`, `list.index`, and `list.count`
- set element insertion
- dictionary-key use

Named function values, closures, `random.Rng`, opaque FFI handles, and values
containing any of those types do not define equality. The diagnostic names the
missing relation before execution can reach a backend identity comparison.

**`AU2010` union member or context.** This code reports:

- a value that is not a direct member of the expected union
- a union spelling without enough context
- a type parameter that a union member argument cannot determine
- an extern signature whose union is not the one admitted `Handle | None`
  result, such as a union parameter or any other union result

**`AU2011` ambiguous union injection.** A literal that more than one member
could accept reports `AU2011`.

**`AU2012` cyclic type alias.** A cyclic transparent alias reports `AU2012`.

**`AU2013` type arm coverage.** Missing, duplicate, unreachable, or
nonmember union type arms report `AU2013`. So does a `match` on a trait
object with no final `case _:`, or with an arm whose type can never be the
one the trait object holds.

**`AU2014` invalidated narrowing.** A member use through a place whose
`None`-test narrowing was invalidated reports exactly this message:

``narrowing of `PLACE` no longer applies after OPERATION; test the current value again``

`OPERATION` is `assignment`, `a mutable match`, `a call with mutable access`,
or the mutating operation that exposed the place. The diagnostic carries two
related labels: `narrowed by this test` at the test and `invalidated here` at
the invalidation.

**`AU2015` callable contract mismatch.** A callable's complete contract is its
exposed names, keyword-only boundary, default availability, call kind, and
obligations. `AU2015` reports a value whose complete contract differs from the
one required, in these cases:

- at a bare written destination, a rebinding, a branch join, a container
  literal, or a generic observation that would need an invented common contract
- a lambda that does not meet its expected contract
- an invalid thin-alias adaptation
- a packed call kind that would strengthen

The message names the difference. A safe restriction requires an explicit
`Unary(function)` adapter or a `Callable[...]`/`TaskCallable[...]` constructor.
A bare written contract never performs that restriction.

**`AU2017` context manager protocol.** A `with` item must be a builtin
resource or a class with a valid `__exit__(mut self)` or `close(mut self)`.
`AU2017` reports these cases:

- an item whose type is not a class, such as `int64`
- a class with no `__exit__`, or an `__exit__` that does not take `mut self`
  alone or does not return `None` or `Result[None, E]`
- an `__enter__` that does not take `mut self` alone, or that returns
  something other than `None` or a view of `self`
- an exit that returns `Result[None, E]` inside a function that does not
  return `Result[_, F]` with `F` equal to `E` or convertible from it

```aura check-fail:AU2017
class Plain:
    value: int64

def main():
    with item = Plain(value=1):
        pass
```

Add `def __exit__(mut self) -> None` to the class, or move the item out of
the `with` header.

**`AU2018` unused result.** An expression statement drops its value, and a
dropped `Result` would hide its error. `queue.put(value)` returns one, as do
`process.run(...)` and the network calls.

```aura check-fail:AU2018
def main():
    parse_int64("12")
```

Use the value with `try` or `match`, or write `_ = parse_int64("12")` when
the outcome really does not matter.

**`AU2042` invalid docstring or documentation limit.** The parser reports
`AU2042` in these cases:

- a triple-quoted string in a class body that is not the class docstring and
  not on the line directly after a field
- a triple-quoted string in an enum body after the enum docstring, or in a
  trait body after the trait docstring
- a triple-quoted string in an `impl` body
- one docstring over 65,536 UTF-8 bytes
- a module's public documentation over 4,194,304 UTF-8 bytes in total

A limit message gives the measured and permitted byte counts. See
[Docstrings And API Docs](/manual/docstrings) for the documentation positions.

**`AU2043` invalid Display implementation.** The checker rejects an
`impl Display for T:` block that breaks a rule in
[The `Display` Trait](/manual/generics-and-traits#the-display-trait). An
overlap carries a related label at the earlier implementation. The help names
the accepted form, such as `impl[T] Display for Box[T]:`.

**`AU2044` invalid property declaration.** The message names the getter and
the rule it breaks, and a related label points at the `@property` line. The
parser also reports `AU2044` for an `@property` line that is not directly
before a class method, and for a repeated marker. Another decorator in a class
body is `AU2005`.

**`AU2045` invalid property use.** The message names the property and the
rejected action, such as ``property `total` is read-only and cannot be
assigned``. A property produces a fresh value on each read, so it has no place
to write, borrow mutably, or view. Call syntax reports ``property `total` is a
computed value, not a method, and cannot be called``.

**`AU2046` invalid derived implementation.** The message names the type and,
for a field or payload, its name and type, such as ``cannot derive `json.Codec` for
`Bag`: field `items` has the type `set[str]`, which a derived `json.Codec`
cannot encode``. A derived `tensor.Module` reports a field that holds
weights in a type its `collect` cannot walk. A derived `Hash` or `Ord`
reports a field type with no hash or order, such as ``cannot derive `Hash`
for `Reading`: field `value` has the type `float64`, which has no hash``.

**`AU2047` invalid decorator.** The message names the decorated function and
the rule it breaks, such as ``decorated function `identity` cannot be
generic``. The primary span is the first `@` line, or the parameter that has a
default. A decorator whose type does not fit reports `AU2002` instead, and its
message names the type the decorator must take and return.

**`AU2250` `Eq` implementation replaces `eq`.** `eq` is the structural `==`
of the type, so an `Eq` implementation keeps the default. The primary span is
the `def eq` line. Write `impl Eq for Point` with no body.

**`AU2999` general compile-time rejection.** This is the maintained catch-all
for compile-time rejections that do not yet have a narrower public category. It
is a stable code. It does not permit a tool to omit the code. `AU2999` also
reports a union type argument whose members' contracts are not coherent.

### FFI Boundary Codes

Foreign function interface (FFI) failures use these codes:

| Code | FFI failure |
| --- | --- |
| `AU1101` | Malformed extern bodies, defaults, type parameters, variadics, and raw-pointer syntax, each with dedicated parser guidance. |
| `AU2002` | A type outside the FFI type table. |
| `AU2005` | A reserved raw-pointer contract, a callback argument that is not a named top-level function, or opaque construction. |
| `AU2999` | Package authorization, root dependency reports, and the direct-call-only policy. |
| `AU3004` | An invalid FFI capability. |
| `AU3001`, `AU3008` | Opaque handle moves and task/Queue boundaries keep their usual codes. |
| `AU4001` | A non-canonical C boolean result, meaning a returned byte other than `0` or `1`. |
| `AU4005` | A missing process-global symbol, a null opaque-handle result, or a runtime marshalling failure. |
| `AU4100` | A `blocking` declaration takes a callback or serves as a handle destructor. Remove `blocking` or close the handle explicitly. |

Native aborts, signals, memory faults, and foreign unwinds may terminate the
process. They are not Aura diagnostics. See [FFI](/manual/ffi).

### Ownership Codes

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU3001` | moved value | A use of a value after it moved. | Clone at a deliberate ownership boundary, or change a parameter to `own`. |
| `AU3002` | borrow/loan conflict | An access that overlaps a live borrow or view. | Remove the later use, shorten the scope, select a proven-disjoint place, or create an owned clone. |
| `AU3003` | mutability violation | Mutation through a shared place or view. | Add `mut`, or declare a mutating receiver as `mut self`. For a binding from a bare `match`, write `match mut` or `match own`. |
| `AU3004` | ownership or place mode | A source or target in the wrong ownership or place mode. | Use the mode the operation requires, on an addressable place. |
| `AU3005` | non-copy indexed read | Moving a non-copy value out of a `list`, `dict`, or constant tuple index, or a shared read of an element that cannot be cloned. | Use a `view`, `.clone()`, `pop`, `remove`, or tuple unpacking. |
| `AU3006` | non-copy indexed compound assignment | A compound assignment such as `+=` on a non-copy `list` or `dict` element. | Rewrite the update so it needs no hidden clone or move of the stored value. |
| `AU3007` | non-cloneable state duplication | Copying a value that holds `random.Rng`, a live resource such as `fs.File`, an opaque FFI handle, or a capturing closure environment. | Move or remove the existing value, or construct a new generator from an explicit seed. |
| `AU3008` | non-transferable task/Queue boundary | A task capture, task result, or Queue payload that cannot cross to another task worker. | Pass owned transferable data, and keep host authority on its owning task. |
| `AU3009` | single-consumer task-result duplication | Copying the right to observe a task's result. | Keep one owner of the task handle and observe its result once. |
| `AU3010` | view escape or returned provenance | A view that outlives or does not come from its declared origin. | Return an owned clone, index, or handle, or keep the loan inside the owner's region. |
| `AU3011` | collection mutation under a live element view | `append`, `remove`, dictionary assignment, or another structural change of a collection while a view of one of its elements or entries is live, or a write to an element the view may select. | End the view first, or write a different literal position. |
| `AU3012` | definite initialization | Inside `__init__`, a read of a field before it is set, an assignment to a field set on only some paths, or a use, escape, or return of `self` before every field is set. | Set the field on every path first, or move the use after the last field assignment. |
| `AU3020` | partial move from a class with a drop hook | A move would leave the hook with an uninitialized field. | Move the complete owner or borrow the field. |
| `AU3030` | module state access | A hosted module declares a mutable cell, or an operation borrows mutable module storage. | Use an immutable synchronization handle in a hosted module. Snapshot a cell before borrowing it. |
| `AU3031` | fixed array would duplicate a non-copy element | An operation would duplicate an element that is not Copy. | Construct each element individually or use a Copy element type. |
| `AU3032` | place has no writable stable address | A writable pointer is requested for an immutable place, temporary or bit-field. | Take the address of stable, writable storage. |
| `AU3033` | borrow of a C bit-field | A borrow requires an independent address for a bit-field. | Read its value into a local or assign to the field directly. |
| `AU3035` | assembly output binding | An output lacks a distinct writable scalar destination. | Bind each output to its own mutable scalar. |

The guidance these diagnostics carry is described under
[Ownership Diagnostics](#ownership-diagnostics).

A **view** is a borrowed access to a place, written `view` or `view mut`. A
**Transfer** type is one whose values can cross a task-worker boundary.
Transfer is compiler-derived and has no builtin source-level trait surface.

**`AU3002`, `AU3003`, and `AU3004` with views.** For an explicit view,
`AU3002` labels both the view creation and the final use that keeps its
inferred region live. Removing a later use can shorten the loan. Otherwise,
shorten the lexical scope, select a proven-disjoint place, or create an owned
clone. `AU3003` covers mutation through a shared view and calling a
mutable-repeatable closure through an immutable place. `AU3004` covers
non-place sources, immutable mutable-view targets, and unsupported projections
such as set elements and slices.

**Bound methods.** `AU3002` rejects binding a non-Copy shared or mutable
parameter. `AU3004` rejects binding a view of a non-Copy value. A Copy receiver
reached either way is snapshotted and reports nothing.

**`AU3005` and `AU3006` indexed access.** `AU3005` rejects a direct `list` or
`dict` indexed read that selects a non-copy element or value. It also rejects
constant tuple indexing that selects a non-copy element. A `view` of the
element or entry is a place read and is accepted. So is a field access through
it, such as `users[i].visits`.

For collections, the `AU3005` guidance follows the same clone-safety
classification as the rejection:

- A clone-safe type is directed to the explicit cloned `get` surface.
- A type carrying non-cloneable `random.Rng` state is directed to `remove`
  alone, because `AU3007` would reject `get` on it.
- A type carrying a live resource is directed to a `view` or to `remove`,
  for the same reason.
- An unresolved generic type is told that `get` requires a clone-safe type,
  and `remove` is offered unconditionally.

For tuples, unpack the whole tuple to move its non-copy elements.

`AU3006` rejects the matching `list` or `dict` indexed compound assignment. The
read-modify-write would otherwise need a hidden clone or a destructive move of
the stored value.

**`AU3007` non-cloneable state duplication.** Protected values include
`random.Rng`, live file, process, and network resources, opaque FFI handles,
and capturing closure environments. The check
follows them through collections, user classes, enum payloads, and other value
wrappers.

A generic definition over unresolved types records an inferred clone-safety
obligation. `AU3007` is emitted in three cases:

- at an unsafe concrete specialization
- when a concrete requirement cannot be proved
- when an implementation would strengthen its trait method's contract

`list.filter` clones accepted source elements into a fresh result. It
establishes the same obligation, so it rejects `list[random.Rng]` or a
transitive wrapper.

`random.Rng` is not Transfer. A task that returns it and a Queue that carries
it are rejected with `AU3008`, and the task handle is not copyable. Moving or
removing a generator within one owning task stays valid, because it leaves one
owner.

**`AU3008` non-transferable task/Queue boundary.** This code reports a captured
argument, task result, or Queue payload that cannot cross a task-worker
boundary. The diagnostic names the failed boundary. It follows the specialized
type to the first non-transferable leaf, including its field, tuple element,
collection component, or enum payload path. For example, it explains that a
`Job` cannot cross because `Job.source` contains `fs.File`. It does not stop at
"`Job` is not Transfer."

The `AU3008` guidance follows these rules:

- It recommends passing owned transferable input and output data instead of a
  non-copy shared or mutable capability.
- It recommends keeping live host authority or `random.Rng` on its owning task.
- It may explain that reading Copy data materializes an owned snapshot. It must
  not claim that all borrowed Copy captures fail.
- It never proposes an `impl Transfer`. An ordinary user trait also named
  `Transfer`, and its implementations, do not alter the structural property.
- For a trait object it recommends declaring the trait with the prelude
  `Transfer` as a supertrait. An `impl` of such a trait for a type that is not
  Transfer reports `AU3008` at the `impl`, and so does `impl Transfer for T:`.
- A type argument that does not meet a `T: Transfer` bound reports `AU3008`
  at the call, with the same path to the leaf.

A task callable contract that returns a view also reports `AU3008`.

**`AU3009` single-consumer task-result duplication.** This code rejects an
operation that would duplicate an existing single-consumer task-result
observation right. It covers explicit clone, clone-producing `get`, and
implicit collection or aggregate copy. It is not a Transfer-boundary failure.
The contained task handle is Transfer, but it is non-copy because its result is
non-repeatable.

Two related cases use other codes:

- A later use of the same binding after a consuming result observation is
  `AU3001`.
- Trying to consume the right through shared access is `AU3002`.

**`AU3010` view escape or returned provenance.** This code rejects:

- a view that escapes into ordinary storage
- a returned view whose expression does not derive from its declared receiver
  or parameter origin
- an invalid returned kind
- a call whose origin is not an addressable place
- a function type whose `view` result names an origin that is not one of its
  named parameters
- a function type with a `view mut` result over a non-`mut` origin
- a `Span[T]` in an owned position, such as a field, an owned local, or an
  owned result
- a call that returns a `Span[T]` and is not bound with `view`
- a function with a `Span[T]` parameter or result used as a function value,
  or a lambda that captures a span

The diagnostic identifies the declared origin and the incompatible expression
or destination. Return an owned clone, index, or handle when the access must
escape. Otherwise, keep a local or closure loan synchronous and inside the
owner's region.

**`select(...)`.** These codes apply to a `select` call:

| Code | Cause |
| --- | --- |
| `AU3009` | The same statically visible non-repeatable Task source appears twice in one call. |
| `AU3002` | A non-repeatable Task does not arrive through owned access. `select` consumes all such observation rights at entry and abandons the losers. |
| `AU2004` | A call-shape error, such as an empty call or a named source. |
| `AU2002` | An invalid source kind, or an inconsistent Queue/Task category type. |

### Compile-Time Evaluation Codes

| Code | Cause | Fix |
| --- | --- | --- |
| `AU3025` | A required initializer cannot produce a build-time value. | Remove the runtime dependency, or use an ordinary binding for startup initialization. |
| `AU3026` | A pure initializer traps. | Follow the Aura call frames and fix the failing operation. |
| `AU3027` | An initializer exceeds the evaluation step limit. | Reduce iteration or recursion. |
| `AU3028` | An initializer exceeds the evaluation memory limit. | Reduce allocation and intermediate data. |

[Compile-time evaluation limits](/manual/compile-time#module-bindings)

### WebAssembly Codes

| Code | Cause | How to fix |
| --- | --- | --- |
| `AU3100` | An import or operation needs a host service the target lacks. | Use a [supported operation](/manual/webassembly#runtime-limits) or build for a native target. |
| `AU3101` | The output mode, entry point or exported name does not fit the target. | Give a WASI command a `main()`. Use `--lib` with named exports for `wasm32-unknown-unknown`. Move top-level statements into functions, avoid reserved names and omit [incompatible flags](/manual/webassembly#setup). |
| `AU4110` | A required tool or target library is missing, or linking failed. | Check the linker message and follow [WebAssembly setup](/manual/webassembly#setup) to install matching tools and libraries. |

### Runtime Codes

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU4001` | general runtime trap | A failed `assert`, a NaN or infinite float in `json.dumps`, an invalid timer `Duration`, or an invalid runtime state. | Fix the condition or input the message names. |
| `AU4002` | arithmetic overflow or underflow | Checked arithmetic that leaves its type's range. | Keep values within the range of their type. |
| `AU4003` | bounds or lookup violation | An index, slice endpoint, or interval outside its valid range. | Check the value against its range before the operation. |
| `AU4004` | zero divisor | Division by zero. | Check the divisor before dividing. |
| `AU4005` | resource, allocation, or I/O failure | An exceeded size limit, allocation failure, or stack exhaustion. | Stay within the documented limit, or request more stack. |
| `AU4006` | invalid runtime configuration | An invalid `AURA_WORKERS`, `AURA_BLOCKING_WORKERS`, or `AURA_BLOCKING_QUEUE_CAPACITY` value. | Set the variable to a positive decimal integer, or unset it. |
| `AU4007` | numeric Array shape or reduction violation | Array shapes that do not broadcast, an axis outside the rank, or `min`, `max`, or `mean` of an empty Array. | Match the shapes, or check that the Array is not empty. |
| `AU4009` | contract violated | A `requires` condition was false when the function was called, an `ensures` condition was false when it returned, a loop or class `invariant` was false, or a `decreases` measure went below 0 or did not get smaller. | Fix the caller for `requires`, or the function or loop body for the others. The message names the clause. |
| `AU4011` | stopped by a sandbox | A program under `aura run --sandbox` used more memory, CPU time or time than its limits allow. | Raise the limit, or fix the program. See [Sandbox Module](/manual/sandbox#a-whole-program). |
| `AU4012` | time budget used up | A call made with `control.budget` took longer than its time. The caller gets this trap in `Err`. | Give the call more time, or make it do less. See [`control.budget`](/manual/failure-recovery#control-budget). |
| `AU4030` | module state outside freestanding execution | Hosted execution encounters a freestanding module cell. | Build the entry point with the freestanding profile. |
| `AU4031` | fixed array index out of bounds | An inline array index lies outside its length. | Use an index from zero through length minus one. |
| `AU4032` | invalid raw pointer value | A raw pointer operation encounters an invalid runtime value. | Check the pointer representation and validity of the access. |
| `AU4033` | value exceeds C bit-field width | The assigned integer exceeds the bit-field width. | Store an unsigned value that fits the declared width. |
| `AU4034` | invalid integer operation argument | A rotation receives a negative count. | Supply a nonnegative count. |

Each runtime code's precise causes are listed under
[Runtime Traps And Backtraces](#runtime-traps-and-backtraces).

**`AU4007` numeric Array structural failures.** `AU4007` reports:

- rank-zero or negative-dimension construction
- a `from_list` count mismatch
- an operator, comparison, or `choose` whose shapes do not broadcast
- a reduction axis outside the rank
- a direct coordinate-count or runtime-rank mismatch
- an index with more components than the runtime rank
- a `reshape` or `permute` the Array's shape does not allow
- a slice assignment whose value does not broadcast to the selection
- `min`, `max`, or `mean` of an empty Array or an empty lane

Shape-product or element-count overflow and allocation failure stay `AU4005`.
Out-of-range coordinates and invalid slice bounds or steps stay `AU4003`.
Absence from the optional `get` is ordinary `None`. Method `set` traps on an
invalid coordinate or rank.

**Repeated task-result claims.** Runtime containment for non-repeatable
results is separate from the static errors above. If a backend defect or a
foreign handle reaches a second runtime claim, Aura traps with `AU4001` and
this message:

``task result has already been observed; non-repeatable task results allow exactly one observing attempt``

It never returns or clones the stored value. The same defense applies when
malformed backend state reaches `select`. An already-claimed or duplicated
non-repeatable Task traps with `AU4001` before any result is delivered.

### Warnings

`aura check`, `aura run`, and `aura build` report the compiler warnings
below. A warning keeps its diagnostic code when you turn it into an error.
Use `aura check --deny-warnings app.au` for one command. For a package,
set this in `Aura.toml`. Each of these warnings is also an `aura lint` rule,
so `aura lint` reports it once, under the same code. The other
[lint warnings](#lint-warnings) come only from `aura lint`.

```toml
[build]
deny_warnings = true
```

| Code | Cause | How to fix |
| --- | --- | --- |
| `AU2200` | An import is unused. | Remove it or use the imported name. |
| `AU2201` | Control cannot reach a statement. | Move the statement before the exit or remove it. |
| `AU5001` | Nothing reads a local or loop binding. | Remove the binding or start its name with `_`. |

The compiler checks for unused names only in modules that check successfully.
A `with` binding keeps a resource open and is exempt from `AU5001`.
To silence a warning, end its line with `# allow(CODE)`. The lint rule's
`# aura: allow(rule)` comment, `@allow("rule")` on the function, and
`allow = ["rule"]` in the package's `[lint]` table also silence it; the rules
are `unused-import`, `unreachable-code`, and `unused-variable`.
Other warnings still apply. The comment cannot silence an error.

<<< ../../examples/tooling/diagnostics.au{aura}

Remove the comment after `previous = reading(41)` to see `AU5001`.
The [spec lints](/manual/verification#spec-lints) in `aura verify` use
`@allow` on the function. For these lints, `--deny-warnings` has the same
effect as `--strict`.

### Lint Warnings

`aura lint` reports these and the [compiler warnings](#warnings) above.
Other commands report only the compiler warnings.
`aura lint --fix` removes a whole unused import line (`AU2200`). Each is a warning unless
the package or command line sets its rule to `deny`. See
[Linting](/manual/cli-and-tooling#linting) for the rules' exact scope and how
to turn them off.

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU2271` | unused private function | A helper that nothing calls, or one other modules should call but that is not `public`. | Remove it, or mark it `public`. |
| `AU2272` | unused parameter | A parameter the body never reads. Off by default. | Remove it, or start its name with `_`. |
| `AU2274` | comparison with a bool literal | `flag == true` or `flag != false`. | Write `flag` or `not flag`. |
| `AU2275` | constant condition | `if true:`, `elif false:`, or `while false:`. | Remove the test, or test what you meant. |
| `AU2276` | self-assignment | `x = x`. | Remove it, or assign the value you meant. |
| `AU2277` | f-string with nothing to interpolate | `f"text"` with no `{}` placeholder. | Drop the `f`. |
| `AU2278` | redundant pass | `pass` in a block that has other statements. | Remove it. |
| `AU2279` | name breaks the naming style | `camelCase` functions or locals, `snake_case` classes. | Use `snake_case` for functions, parameters, and locals, and `PascalCase` for types and variants. |
| `AU2280` | todo stub left in the code | A `todo` stub. | Write the body. |

### Verifier Diagnostics

`aura verify` reports these for each check it could not prove. Other
commands never report them. See [Verification](/manual/verification).

| Code | Meaning | Common causes | How to fix |
| --- | --- | --- | --- |
| `AU5101` | check not proved | Inputs exist that make an overflow, a zero divisor, an out-of-range index, a failed `assert`, or a false contract clause happen. The note gives a counterexample. | Fix the code, or state the missing fact as a `requires`, `invariant`, or callee `ensures`. |
| `AU5102` | solver could not decide | The solver ran out of time or gave up, often on nonlinear arithmetic. | Raise `--timeout`, or add an `assert` or `invariant` that narrows the case. |
| `AU5103` | solver unavailable | No Z3 or cvc5 on `PATH`, `AURA_SMT_SOLVER` or `--solver` names a missing program, or the solver stopped. | Install Z3 or cvc5, or point `--solver` at it. |
| `AU4035` | assembly proof boundary | Verification encountered assembly whose effects it cannot prove. | Keep runtime checks around the machine operation. |
| `AU5104` | check outside the verified subset | The check reads the result of a step the verifier does not model yet, such as `split`, `sum`, a nested comprehension, an `int128` bit operation, a power with a large or unknown exponent, or a contract expression it cannot read. The message names the step. No counterexample is given. | Keep it as a runtime check, or restate the code or the contract with modeled operations. |
| `AU5120` | contract can never hold | The `requires` clauses and class invariants a function assumes on entry contradict each other, so no call can meet them and every check in the function would pass for nothing. | Fix the contradictory clause. The function does not count as proved until some input meets its contract. |
| `AU5122` | function marked @verified has unproved checks | A function marked `@verified` has a check that failed, is not modeled, or is undecided. The note counts them, and each has its own diagnostic. | Fix or restate each open check, or mark the function `@trusted("reason")` instead. See [Functions That Must Verify](/manual/verification#functions-that-must-verify). |
| `AU5123` | solvers disagree | With `aura verify --cross-check`, the first solver proved the check and the second solver found inputs that break it; or with `aura verify --engine check`, the built-in proof engine proved it and the solver found such inputs. One of them is wrong. The check counts as undecided, and a package run fails. | Report the check and the solver versions. Until the disagreement is resolved, treat the check as not proved. See [Cross-Checking With a Second Solver](/manual/verification#cross-checking-with-a-second-solver). |
| `AU5150` | todo stub | The function's body is a `todo` stub, or one of its paths ends in one. Callers are verified against its contract, and a run that reaches the stub stops with `AU4001`. The function is runtime-checked. | Write the body. See [Stubs](/manual/verification#stubs). |
| `AU5151` | verification stopped the build | `aura build`, `aura run` or `aura test` verified the program first, and a function fails the package's level: at `contracts`, a written contract clause or `assert` is not proved; at `strict`, any check is not proved. Each open check has its own diagnostic above this one. | Prove the check, mark the function `@trusted("reason")`, or pass `--no-verify` for one command. See [Verification in Every Build](/manual/verification#verification-in-every-build). |
| `AU5152` | no solver found | A build found no SMT solver, so only the built-in proof engine proved checks. The rest stay runtime checks, and the build goes on. | Install Z3, or set `AURA_SMT_SOLVER` to its path. Release archives ship Z3 in the `solver` folder next to `aura`. |
| `AU5153` | verification skipped | The command was given `--no-verify`, or the package sets `[verify] level = "off"`. The program's checks stay runtime checks. | Drop the flag or the setting to verify again. |
| `AU5154` | program not verified | The program holds inline assembly, which the verifier cannot follow. At level `contracts` the build goes on, and the checks stay runtime checks. At `strict` the build stops with `AU4035`. | Nothing to fix at `contracts`. At `strict`, set `[verify] level = "contracts"` for the package. |
| `AU5165` | proof depends on solver luck | A warning from `aura verify --stability`: the solver proved the check, then did not prove it again with another random seed or half the time limit. The check stays proved. | Make the proof plain with an `assert ... by`, a `calc` chain, a lemma call, or a quantifier `trigger`. See [Proof Stability](/manual/verification#proof-stability). |
| `AU5170` | public function without a contract | A public function has no `requires` or `ensures` and inherits none from a trait. A warning, or an error with `aura verify --strict`. | Write the contract, or `@allow("missing-contract")`. See [Spec Lints](/manual/verification#spec-lints). |
| `AU5171` | ensures says nothing about the result | An `ensures` reads only inputs, not `result` or anything the function may change. | Name `result` or a `mut` parameter, or move the fact to a `requires`. |
| `AU5172` | ensures holds with the body erased | An `ensures` follows from the `requires` and the types alone. | State what the body computes. |
| `AU5173` | requires that no check needs | Every check of a proved function stays proved without this `requires`. | Drop it, or keep a domain restriction with `@allow("unused-requires")`. |
| `AU5174` | example contradicts the contract | No result the `ensures` allows gives the `example`. | Fix the example, or the `ensures` that rules it out. See [Examples](/manual/verification#examples). |
| `AU5240` | library function not proved | `aura verify --std <module> --strict` found a standard library function that is runtime-checked. | Prove its checks, or mark it `@trusted("reason")`. See [Library Contracts](/manual/library-contracts#the-library-gate). |

## Diagnostic Structure

Every diagnostic contains all of these fields:

| Field | Meaning |
| --- | --- |
| `code` | stable `AU####` identifier |
| `severity` | `error`, `warning`, `information`, or `hint` |
| `message` | concise primary explanation |
| `primary_span` | optional path and source range for the failed operation |
| `secondary_spans` | related source ranges, each with a label |
| `notes` | contextual facts that do not prescribe a change |
| `help` | actionable human guidance |
| `edits` | source replacements with an applicability classification |
| `call_frames` | Aura call frames, ordered innermost first |
| `task_ancestry` | structured task parentage, ordered youngest first |

Source diagnostics use `error` and `warning`. Read the severity on each
diagnostic to distinguish them.

Compiler and CLI spans use one-based line and column numbers. Each structured
span is a half-open range with `start` and `end`. Current token diagnostics may
use a one-column primary range. The LSP bridge converts these ranges to the
zero-based line and character coordinates that the Language Server Protocol
requires.

## Automatic Fixes

Run `aura check --fix app.au` to apply machine-applicable edits and check
the result again. A remaining error still makes the command fail. Use one
target and a file on disk. `--fix` rejects `--stdin` and `--all-targets`.

With an `Aura.toml`, the command can also edit checked modules under the
package's source root. It skips dependency packages. Without a manifest,
it edits only the named file. Review the changes before committing.

An edit specifies the file, the range to replace and the replacement text.
An empty range inserts text. An empty replacement deletes text. For example,
the edit for `AU5001` replaces `previous` after you remove the comment.

```json
{
  "path": "examples/tooling/diagnostics.au",
  "start": { "line": 7, "column": 5 },
  "end": { "line": 7, "column": 13 },
  "replacement": "_",
  "applicability": "machine-applicable"
}
```

The compiler can suggest a missing import, correct a misspelled name,
insert `mut` or add a return type. It can also remove an extra literal
argument or supply missing match arms in simple cases. A diagnostic may
give guidance without an edit when several fixes are possible.

Tools should apply only edits marked `machine-applicable` to the source
they checked. Reject overlapping changes and apply edits from the end of
the file toward the start so earlier positions stay valid. Never derive an
edit from message text.

## Human-Readable Form

The first line gives the severity and code, such as `warning[AU5001]`
or `error[AU2001]`.

```text
error[AU2001]: unknown name `missing`
 --> path/to/file.au:2:11
  |
2 |     print(missing)
  |           ^
```

The rest of the diagnostic follows in labeled records:

- related spans as `related`
- context as `note`
- proposed actions as `help`
- source replacements as `fix`

A source-backed diagnostic uses the path and source context where it was
detected. For a failure in an imported module, that is the imported module, not
its importer. If no valid source line is available, the renderer still emits
the code, the message, and the best available location.

## JSON Form

`aura check --format json` writes one JSON document. `aura run --format json`
and `aura build --format json` use the same document for compile failures. The
top-level `schema_version` is currently `1`, and `diagnostics` is an array.

Read every entry in `diagnostics`. An empty array means the check found no
diagnostics. A successful check can include warnings. An unsuccessful one
can include several errors. This report shows one unknown name.

```json
{
  "schema_version": 1,
  "diagnostics": [
    {
      "code": "AU2001",
      "severity": "error",
      "message": "unknown name `missing`",
      "primary_span": {
        "path": "path/to/file.au",
        "start": { "line": 2, "column": 11 },
        "end": { "line": 2, "column": 12 }
      },
      "secondary_spans": [],
      "notes": [],
      "help": [],
      "edits": [],
      "call_frames": [],
      "task_ancestry": []
    }
  ]
}
```

Field shapes:

- `primary_span` is `null` when no source location exists.
- A secondary span has the same `path`, `start`, and `end` fields, plus a
  string `label`.
- Each edit has `path`, `start`, `end`, `replacement`, and `applicability`.

A successful `aura check --format json` writes its report to standard
output. Failed checks write the report to standard error. `run` and `build`
write warning reports to standard error and preserve program output and
build artifacts.

A direct run that performs long native work may also write one
schema-version-1 status document on standard error. Its `progress` array
contains the exact wait and rebuild notices. If `auto` falls back
successfully, the same document contains
`"fallback":{"from":"direct","to":"mir","reason":"..."}`. If the fallback then
fails, its progress and the direct failure are kept as notes in the one
diagnostic document.

Every diagnostic entry contains both frame arrays. They are present even for
compile-time and pre-user-code failures, where they are empty.

- A call-frame record contains `function` and a `span`.
- A task-ancestry record contains `task_function`, `task_entry_span`,
  `parent_function`, and `spawn_span`.
- Each frame span carries its own `path`, `start`, and `end`. A frame defined
  or spawned in an imported module is never labeled with the entry module's
  path.

The frame arrays are an additive schema-version-1 extension. Schema-version-1
readers MUST ignore unrecognized object members while still validating the
fields they use. The compiler-service semantic-interface version is `20`.

Use the exit status and the structured report. Avoid parsing the human
renderer.

## LSP Contract

The compiler service owns editor diagnostics. Its analysis record carries the
same code, severity, message, secondary spans, notes, help, edits, call frames,
and task ancestry. In this editor shape, frame spans use zero-based
`file_path`, `line`, `start_character`, and `end_character` coordinates.

The JavaScript language-server bridge maps each part to the LSP:

- the primary span to the LSP range
- secondary spans to `relatedInformation`
- the code to `Diagnostic.code`
- the remaining metadata to `Diagnostic.data`

The server publishes diagnostics for each file, including warnings.
Select a diagnostic with a machine-applicable edit to apply it as a quick
fix. The editor can still show definitions and hover information for code
the compiler could check.

The language server has no semantic-diagnostic implementation of its own. If
the compiler service is unavailable, lexical recovery may keep basic editor
navigation usable. It MUST NOT invent semantic success or fabricate compiler
diagnostics.

## Ownership Diagnostics

Ownership diagnostics use the `AU30xx` band. When the checker has both sites,
the primary span identifies the invalid later operation. A labeled secondary
span identifies the earlier move or borrow that made it invalid.

Where it applies, the guidance names the smallest explicit repair:

- change a parameter to `own`
- clone at a deliberate ownership boundary
- use the appropriate borrow loop form
- add `mut`
- declare a mutating receiver as `mut self`

When a repair is a local, unambiguous source replacement, the diagnostic also
carries a machine-applicable edit.

Guidance does not relax the ownership rules. Aura never inserts a hidden clone
or converts a borrow into ownership to recover from an error.

For example, consuming a bare shared parameter reports that parameter `x` is
borrowed. It recommends declaring it as `own str` to take ownership, or cloning
the value before consuming it. The parameter name and concrete type in that
message come from the rejected declaration.

**`AU3007` guidance.** It offers the two explicit single-owner exits: move or
remove the existing value, or construct an independent generator from an
explicit seed. It does not offer `.clone()` on any type whose value contains or
may contain `random.Rng`. Clone-producing aliases, including collection reads
and task-result observations, follow the same rule as a direct clone.

**Retained borrows.** A binary left operand, index base, method receiver, or
indexed-assignment target may keep a non-copy borrow alive through later
inputs. An overlapping later mutable borrow or consumption is then `AU3002`.
The conflicting later access is the primary span. The retained selection is a
labeled borrow-origin secondary span. Guidance may suggest an explicit clone
when the type supports it, or a separate earlier mutation. The compiler does
not deep-clone implicitly.

## Python-Shaped Source Guidance

`AU2005` gives focused guidance where Python-looking source has an Aura
spelling. Maintained hints cover:

- `True`/`False`
- `.append(...)`
- `is` and `is None`
- `try`/`except`
- `str(...)` constructor-shaped source, which is directed to Aura string
  literals

Related diagnostics cover missing `mut`, consuming calls, integer `/`, typed
`self: Type`, tab indentation, and single-quoted f-strings.

Hints MUST name an available spelling when one exists. For an unavailable
form, they MUST name a working expression or statement form. The complete hint
family is pinned under `crates/aura-compiler/tests/fixtures/python-hints/`.

These forms are accepted, and their fixtures assert the spellings: `in`,
`not in`, chained comparisons, `len(...)`, `str(...)`, and contextually typed
expression lambdas.

### Comprehensions

Eager list, set, and dictionary comprehensions are accepted. A bare
generator expression that is not a call's only argument receives this exact
`AU2005`:

    a generator expression must be the only argument of a call; put it in parentheses

`mut` or `own` in a comprehension clause is malformed syntax. It receives
`AU1101` with this exact message:

    comprehensions use bare iteration; remove `mut` or `own` and write `for name in values`

The bare form keeps the iterable's ordinary contract, including owned receive
items for Queue.

### Slices

Owned list and str slicing, with or without a step, is implemented. Slice
assignment to a list or `str` reports `AU2005` with this exact message:

    slice assignment is unavailable because slices are owned copies; mutate the source by index or build a new value

An `Array` accepts slice assignment. A slice among several index
components, as in `values[0, 1:]`, is an Array form, and reports `AU2003`
on any other type. A zero step, or a negative-step slice whose start is
outside the value or whose end exceeds its start, stops the program with
`AU4003`.

Other slice rules:

- Written slice endpoints use the `int64` index domain. A mismatched bound
  reports `AU2002`. Fixed-width narrower integers widen losslessly at that
  position.
- A list slice that would duplicate `random.Rng`, an opaque FFI handle, or a
  capturing closure environment reports `AU3007`.
- A list slice that would duplicate a non-repeatable Task result right reports
  `AU3009`.
- An endpoint outside `0..=len` after one negative normalization, or a start
  greater than its end, traps with `AU4003`.

Unlike Python, Aura never clamps a slice endpoint.

### String And Format Diagnostics

String literal and format diagnostics point at the smallest location that
proves the error.

| Code | Cause |
| --- | --- |
| `AU1001` | A malformed or unterminated ordinary, triple-quoted, or raw string, including a later physical line that contains an invalid escape. |
| `AU1002` | A raw or triple-quoted f-string prefix. The guidance names the supported form. |
| `AU1101` | Malformed static format grammar, a replacement field inside a spec with a spec of its own, unsupported codes, or a width or precision above `1_000_000`. |
| `AU2002` | A valid specification that does not fit the interpolation's static type. |
| `AU2233` | A spec with replacement fields on a value that is not a number, `str`, or `bool`. |
| `AU4001` | A spec built when the program runs that is malformed or does not suit the value. |
| `AU4003` | An empty separator in `str.split_once` or `str.rsplit_once`, an empty text in `str.count`, or a negative `str.repeat` count. |
| `AU4005` | Constructed string output above the 64 MiB limit. The trap happens before the oversized append changes the partial result. `str.repeat` checks the full size before it allocates. |

Python allows decimal grouping without an explicit type code, as in
`f"{n:,}"`. Aura requires the numeric code: use `f"{n:,d}"`, `f"{n:,f}"`, or
`f"{n:,%}"`. This ties grouping validation to a statically selected numeric
rendering contract.

## Runtime Traps And Backtraces

Runtime diagnostics use `AU40xx` and keep the source span embedded during
lowering. `aura run` keeps any output produced before a trap. It leaves program
standard output intact, renders the diagnostic on standard error, and exits
unsuccessfully.

### Assertions

A failed assertion is `AU4001` at the `assert` keyword location. The message
is exactly `assertion failed` when the assertion has no message. Otherwise it
is exactly the evaluated str, including an empty or whitespace-only value. A
failure while evaluating the condition or the message stays primary. Active
cleanup still runs, but a cleanup failure cannot replace an assertion
diagnostic that is already established.

### Call Frames And Task Ancestry

The MIR runtime and the direct runtime attach the same typed Aura frames to
every trap. MIR is Aura's mid-level intermediate representation.

- Call frames name the Aura function and its defining source span, ordered
  innermost first.
- If the trap occurs in a task, task-ancestry records identify that task's
  entry, its parent function, and the exact source location that started each
  task. They are ordered youngest first.

These are Aura frames, not host Rust, generated-code, scheduler, or
service-worker frames.

Frame records are captured once, when the primary trap is established, before
cleanup or task-state reset. Propagation through callers, Task results, task
groups, or workers does not append observer frames. A child task starts a new
call chain. Task ancestry records its relationship to the parent.

Human rendering builds the `Aura call chain`, `Aura task entry`, and
`Aura task ancestry` note lines from the typed records, after the ordinary
notes. These generated strings are not stored in the structured `notes`. JSON
and LSP clients read the frame arrays without parsing or deduplicating prose.

### Direct Runs In JSON Mode

A JSON-mode direct run carries a native trap to the `aura` parent through a
private fixed-marker pipe and a separate bounded JSON-data pipe. Native
initialization hides both descriptors and marks them close-on-exec before user
code runs. The parent emits one schema-version-1 document. Any buffered
native-build progress appears in its ordinary `notes`.

An Aura trap is distinct from a successful `main() -> int32` that returns a
nonzero status. A signalled trap with a missing or malformed record is a host
failure. `auto` never falls back to MIR after launch. Human-mode direct runs
and standalone direct binaries render the complete diagnostic themselves.

### Which Failures Trap

Checked overflow, zero division, bounds failure, recursion-depth failure, and
an explicitly trapping invalid runtime state are diagnostics. File, process,
network, timeout, cancellation, and protocol operations normally return typed
values instead. The feature page for an API states any exception that traps.

**Duration inputs.** A negative, host-unrepresentable, or deadline-overflowing
`Duration` returns the documented `InvalidInput` or process error when the API
has a compatible typed carrier. A timer API without one traps with `AU4001`. A
deadline overflow never means an unlimited wait.

**`control.retry`.** It doubles a `Duration` backoff only when a later attempt
can use the doubled value. If that doubling exceeds the exact signed `Duration`
range, it traps with `AU4002`. It does not wrap, clamp, return the most recent
`Err`, or compute an unused delay after the final attempt. Worker traps and
current-task cancellation also propagate instead of becoming the worker's `E`.
These inputs are validated before the worker runs:

- `max_attempts < 1` traps with `AU4003`.
- A negative or host-unrepresentable `initial_backoff` traps with `AU4001`.

**Random numbers.** The random module returns plain values, not a
`random.Error` enum.

- `AU4003` reports an empty or reversed `next_int` interval.
- `AU4009` reports an empty or reversed `secure_int` interval and a negative
  `secure_bytes` count, since those break the functions'
  [library contracts](/manual/library-contracts).
- `AU4005` reports a `secure_bytes` count above the fixed per-request ceiling
  of `2147483647`, before any allocation or entropy request. It also reports a
  secure operating-system entropy failure and an allocation failure.

A secure operation never recovers by substituting bytes from the deterministic
generator.

**Task stacks.** An explicit task-stack request has exact type `int64` and an
inclusive 262,144..67,108,864-byte range.

- `AU2002` rejects an out-of-range literal during checking.
- A dynamic value outside that range traps with `AU4005`.
- A stack-allocation or platform-size failure traps with `AU4005`.

Aura never clamps the request or silently substitutes the default.

On the MIR backend, an Aura call traps with `AU4005` when it would leave less
than the interpreter's headroom reserve on the running task's writable
coroutine stack. The guard page below the
requested capacity does not count toward that headroom. The reserve is 128 KiB
in an optimized interpreter build and 224 KiB in a debug-assertion build.

A built program traps with `AU4005` at the entry of a function that can call
itself when less than 128 KiB of the running stack remains. The message on
both backends reads "call stack exhausted while calling ..." and names the
callee. No count limits nested calls.
[Call Depth](/manual/failure-recovery#call-depth) specifies the rule and how
long call chains are shortened in the diagnostic.

**Runtime configuration.** `AU4006` reports invalid process runtime
configuration. `AURA_WORKERS`, `AURA_BLOCKING_WORKERS`, and
`AURA_BLOCKING_QUEUE_CAPACITY` each require a positive decimal integer. Aura
rejects empty, zero, signed, whitespace-padded, non-decimal, non-Unicode, and
overflowing values before user code runs, and an `AURA_WORKERS` count above
4096. The diagnostic names the setting and
renders the supplied value, using a lossy display for a non-Unicode value.
Failure to create the configured blocking-I/O worker set also reports
`AU4006`. The runtime does not fall back to fewer workers or to synchronous
execution.

**JSON.** JSON input-data failures are typed `json.Error` values, not
diagnostics. Parse allocation failure, or exceeding the shared 262,144-value
materialization limit, reports `AU4005` instead. `json.dumps` reports:

- `AU4003` for an indent outside `0..=16` or a value deeper than 128
  containers
- `AU4001` for a NaN or infinite `json.Value.Float`
- `AU4005` when conversion exceeds the same node limit, when encoded output
  would exceed 67,108,864 bytes, or when a controlled conversion or output
  allocation fails

No failed dump returns a partial str.

**Bytes.** Malformed UTF-8, hexadecimal, and base64 input returns
`bytes.Error`. The error includes the relevant zero-based byte offset or odd
input length when that value fits the retained `int32` payload. A required
offset or length above `2147483647` reports `AU4005` rather than truncating or
wrapping the typed error. These also report `AU4005`:

- a fresh bytes conversion or codec destination above the fixed
  2,147,483,647-byte safety ceiling
- destination-size arithmetic overflow
- allocation failure

The ceiling is independent of the public str and `list` length domains. No
failed operation returns a partial str or byte list.

Unrecoverable host or dependency-internal out-of-memory termination is outside
the catchable diagnostic contract.

## CLI Exit Status

| Status | Meaning |
| --- | --- |
| `0` | command succeeded, help/version was requested, or a `None`-returning program completed |
| `1` | compile, package, build, test, or runtime operation failed |
| `2` | command usage or option parsing was invalid |

For `aura run`, an `int32` result from the entry module's `main` becomes the
requested process exit status. A `None` result completes successfully. The host
operating system may restrict how exit values are represented once they leave
Aura.

`aura test` succeeds only when every selected `.au` program checks and runs
within its timeout and every integer `main` result is zero.

## Internal Errors

An `internal error` message means an implementation invariant failed, or a
defensive check caught malformed internal input. Valid, statically checked Aura
source must not produce one. Panics, host crashes, memory-safety failures, and
hangs are never conforming diagnostic behavior. Treat them as compiler or
runtime bugs.

Design records:
[ADR-0019: Duration conversion and timer policy](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0019-duration-conversion-and-timer-policy.md)
and
[ADR-0033: Structural Transfer and task-result consumption](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0033-structural-transfer-and-task-results.md).
