# Generics And Traits

This page covers generic declarations, inference and explicit specialization, traits, implementations, and how Aura dispatches trait methods and operators.

A generic declaration is parameterized over types. A trait is a nominal interface: it names a set of methods, and a type satisfies it only through an `impl`. Traits provide generic bounds, method dispatch, operator dispatch, supertrait requirements, and `try` error conversion.

Aura has no structural typing. A type whose methods happen to have matching names does not satisfy a trait. It needs a visible, applicable `impl`.

## Generic Declarations

Classes, enums, functions, methods, and implementation blocks can declare type parameters:

```aura
class Box[T]:
    value: T

enum MaybePair[T]:
    One(T)
    Two(T, T)

def identity[T](value: own T) -> T:
    return value
```

- Type parameter names must be unique within their declaration.
- `Self` is reserved and cannot be declared as a type parameter.
- A generic use must supply exactly the declared number of type arguments.
- Generic arguments are invariant. Aura never widens them implicitly or converts them structurally.

A bound follows a type parameter after `:`. Join bounds with `+` to require every one of them:

```aura fragment
def use_value[T: Display + Score](value: T) -> int32:
    print(value.display())
    return value.score()
```

Classes and enums can carry bounds too. The checker enforces them when it resolves a construction, and when bounded generic operations use the specialized value:

```aura fragment
class NamedBox[T: Named]:
    value: T

enum MaybeNamed[T: Named]:
    Some(T)
    Empty
```

[Grammar](/manual/grammar#type-references-and-type-parameters) gives the exact parameter-list forms.

## Inference And Specialization

A generic call infers its type arguments by unifying the argument types with the parameter type patterns. An expected result type, when one is available, adds constraints. Generic class and enum construction infers the same way from the supplied fields or payloads and an expected constructed type.

```aura fragment
boxed = Box(value=7)          # Box[int64]
value = identity("Aura")   # str
```

Every declared type parameter must resolve. The checker does not invent a type for a parameter that appears in no supplied value and no expected context.

Parameter ownership is fixed at the generic declaration. An unconstrained `T` is not assumed copyable, so a bare `value: T` is a shared borrow. It stays a shared borrow even when a call later specializes `T` to a copy type. Write `value: own T` when the body consumes, stores, or returns the argument.

Explicit specialization fixes the type arguments:

```aura fragment
boxed = Box[int64](value=42)
value = identity[int64](42)
ok = Result[int32, str].Ok(7)
```

Explicit arguments must have the exact arity and satisfy every substituted bound. Specialization and indexing share bracket syntax. [Grammar](/manual/grammar#explicit-specialization) gives the parser rules that tell them apart.

### Compiled Copies

A native build compiles a generic function once for each set of concrete type arguments its calls use. `identity(3)` and `identity("Aura")` run separate machine code for `int64` and for `str`, and each works on its own type's values directly. A call whose type arguments are not all known when the program is built, such as a call inside another generic function that the build could not copy, runs one shared version of the function that holds its values boxed. Both give the same results. `aura run` interprets one version of each function.

An error's call chain names the function as it is written, such as `identity`, never a copy.

### Type Parameters As Union Members

A declared type parameter can be a union member, and a generic alias can name such a union. Substitution renormalizes the union. With `V = int64 | None`, the union `V | None` is `int64 | None`. With `V = None`, it is unit `None`. A generic union never keeps a phantom outer tag to tell those results apart.

```aura
type MaybeValue[V] = V | None

def absent[V]() -> V | None:
    return None

def present[V](value: own V) -> V | None:
    return value

def main():
    first: MaybeValue[int64] = present[int64](4)
    if first is not None:
        print(first + 1)
    print(absent[int64 | None]() is None)
    print(present[int64 | None](None) is None)
```

This prints `5`, `true`, and `true`.

Inference binds a union-member parameter to the rest of the argument. Every concrete member of the parameter's union must be a member of the argument, and the remaining members bind the parameter:

- `V | None` infers `V = Dog` from `Dog` or from `Dog | None`.
- `V | None` infers `V = int64 | str` from `int64 | str | None`.

The checker rejects two cases with `AU2010`. One is an argument that leaves nothing for the parameter, such as `None`. The other is a union whose members could belong to more than one parameter. Specialize explicitly in both cases. The checker does not invert normalization.

Inside a generic body, the checker cannot assume that `V`, `W`, and `None` are distinct:

- On `V | None`, `value is None` narrows to `None` and `value is not None` narrows to `V`. That `V` is only the non-`None` refinement. The test does not prove that `V` itself excludes `None`.
- A `None` test on a bare `V` value is decided at run time. So is a `None` test on a union whose only `None` could come from a type parameter.
- A type arm `case V as inner` is rejected with `AU2013`, because `V` is not proved to be one member disjoint from every other arm. Write `case None` and a catch-all instead.

Concrete union properties come from the concrete members after specialization. An unresolved member grants nothing without a bound.

## Inferred Clone-Safety Obligations

Aura infers clone-safety obligations from the clone-producing operations in a callable's body. When such an operation works on an unresolved type parameter, the checker accepts it and records which declared parameters must be safe to clone. A concrete call discharges those obligations after substitution.

A type is safe to clone when duplicating it cannot duplicate `random.Rng` state or a live resource such as `fs.File` through an ordinary class, enum, or collection path. `Task[T]` and `Queue[T]` handles stop this traversal, because an allowed handle copy does not observe or copy `T`. A clone barrier is not an escape from the task-boundary rule. Queue payloads and task results must separately be `Transfer`, and `Task[T]` is non-copy when `T` is not repeatable.

Obligations travel with the callable:

- A generic-to-generic call propagates the obligation to the caller.
- Inference runs to a fixed point and does not depend on declaration order.
- Imported functions and methods keep the resulting contract.
- The same rules apply to ordinary, inherent, associated, task-target, trait, operator, and `From` calls.

There is no source annotation for this obligation in Aura 0.18.

When a type is concrete, a substitution containing `random.Rng` is rejected with `AU3007`. A concrete type whose clone safety cannot be proved is also rejected, conservatively. Moving, removing, receiving, or rearranging one owned value does not produce a clone and adds no obligation.

### Verified Clone-Safety Contracts

These examples pin the observable boundary. The trait examples depend on the conformance rule in [Implementation Method Conformance](#implementation-method-conformance).

A generic clone helper is valid for a safe specialization:

```aura
def duplicate[T](values: list[T]) -> list[T]:
    return values.copy()

def main() -> int32:
    values = [1, 2]
    print(duplicate(values))
    return 0
```

The same callable rejects an unsafe concrete specialization:

```aura check-fail:AU3007
import random

def duplicate[T](values: list[T]) -> list[T]:
    return values.copy()

def reject(values: list[random.Rng]) -> list[random.Rng]:
    return duplicate(values)
```

The requirement survives a generic-to-generic call:

```aura check-fail:AU3007
import random

def duplicate[T](values: list[T]) -> list[T]:
    return values.copy()

def forward[T](values: list[T]) -> list[T]:
    return duplicate(values)

def reject(values: list[random.Rng]) -> list[random.Rng]:
    return forward(values)
```

A signature-only trait method does not let an implementation add a hidden requirement:

```aura check-fail:AU3007
trait Copier[T]:
    def copy_values(self) -> list[T]

class Wrapper[T]:
    values: list[T]

impl[T] Copier[T] for Wrapper[T]:
    def copy_values(self) -> list[T]:
        return self.values.copy()
```

A trait default body can establish the requirement for safe specializations:

```aura
trait Duplicator[T]:
    def duplicate(self, values: list[T]) -> list[T]:
        return values.copy()

class Marker[T]:
    value: T

impl[T] Duplicator[T] for Marker[T]:
    pass

def main() -> int32:
    marker = Marker(0)
    values = [4, 5]
    print(marker.duplicate(values))
    return 0
```

The same contract rejects its unsafe specialization:

```aura check-fail:AU3007
import random

trait Duplicator[T]:
    def duplicate(self, values: list[T]) -> list[T]:
        return values.copy()

class Marker[T]:
    value: T

impl[T] Duplicator[T] for Marker[T]:
    pass

def reject(marker: Marker[random.Rng], values: list[random.Rng]) -> list[random.Rng]:
    return marker.duplicate(values)
```

## Trait Declarations

A trait declares a nominal method contract:

```aura
trait Greeter:
    def greet(self) -> str
```

A trait method whose body is only a docstring is still signature-only. See
[Docstrings And API Docs](/manual/docstrings#trait-methods).

A trait method is either signature-only, ending at the newline, or has a default body after `:`:

```aura
trait Named:
    def name(self) -> str

    def label(self) -> str:
        return "name=" + self.name()
```

A marker trait contains `pass` and no required methods:

```aura
trait Marker:
    pass
```

Trait names and method names must be unique in their scopes. Trait type parameter lists use the plain parameter form:

```aura
trait Mapper[T]:
    def map(self, value: own T) -> T
```

A trait method's own generic parameters can have bounds. Ordinary trait method parameters cannot have defaults.

An obligation inferred from a trait default body is part of the trait method's contract. It is substituted through `Self`, the trait arguments, and the method type arguments, for every implementation and every form of dispatch. A signature-only trait method has no inferred clone-safety obligation.

A trait is private to its defining module unless it is declared `public trait`. Implementation blocks have no exported name of their own and cannot be prefixed with `public`. Their methods become available through the implemented public trait or type when the implementation is loaded.

## `Self`

`Self` denotes the implementing or enclosing concrete class specialization. It is available in the supported type positions of class, trait, and implementation methods:

```aura
trait Combine:
    def combine(self, other: Self) -> Self
```

- `Self` takes no type arguments.
- `Self` is not a global type. An unrelated top-level function cannot use it.
- Inside a trait declaration, `Self` starts as a placeholder. Inside an implementation, it is replaced by the implementation target.

## Implementations

An implementation attaches one trait specialization to one target type pattern:

```aura fragment
class Person:
    name: str

impl Greeter for Person:
    def greet(self) -> str:
        return "hello " + self.name
```

Implementations can be specialized or generic:

```aura fragment
impl Mapper[int32] for Doubler:
    def map(self, value: own int32) -> int32:
        return value * self.factor
```

```aura fragment
impl[T] Mapper[T] for Box[T]:
    def map(self, value: own T) -> T:
        return value
```

```aura fragment
impl Displayable for Box[str]:
    def display(self) -> str:
        return self.value.clone()
```

Target rules:

- The target must have a concrete or generic named outer type, such as `Box[T]`. A bare type parameter target, as in `impl[T] Trait for T`, is rejected.
- Implementation type parameters can have bounds.
- Every parameter used by the target or trait pattern must resolve during applicability checking.

Overlap rules:

- Two implementations with exactly the same trait specialization and target are duplicates. The checker rejects them.
- More general and more specialized overlapping patterns can coexist.
- Dispatch selects the unique applicable implementation with the greatest structural specificity. Equal-best matches are ambiguous and rejected.
- Source order never breaks a tie.

A trait from an imported module can be named through its module, in an implementation, a bound, or a supertrait:

```aura fragment
import shapes

impl shapes.Make for Gadget:
    def make(seed: int64) -> Gadget:
        return Gadget(size=seed)

def build[T: shapes.Make](seed: int64) -> T:
    return T.make(seed)
```

The qualified name and a `from shapes import Make` name the same trait. A module alias works too, as in `impl sh.Make for Gadget` after `import shapes as sh`.

An implementation with neither a body nor a `by` field, such as `impl Ord for Point`, asks the compiler to derive the methods. `Eq`, `Hash`, `Ord`, `Display`, `json.Codec`, and `tensor.Module` can be derived, and the checker rejects any other bodyless implementation with `AU2046`. See [Derived Implementations](#derived-implementations), [Derived Codecs](/manual/json#derived-codecs), and [Modules](/manual/tensors#modules).

Aura 0.18 imposes no separate orphan rule. An implementation must still refer to known, visible types and traits. It takes part only where it is present in the loaded module or package context.

### Delegating To A Field

Write `impl Named for Car by engine` when the owned field `Car.engine` already implements `Named`. The declaration makes a `Car` usable as a `Named` in a concrete call, a generic bound, or a `dyn Named` object.

<<< ../../examples/traits/delegation.au{aura}

An optional suite after `by engine:` can implement individual methods. Other methods call the field's selected implementation, including its overrides of trait defaults. A shared receiver borrows the field, `mut self` updates it in place, and `own self` consumes it. Parameter modes and trait contracts carry through the call. Verification checks the forwarding body against the same contract as a written method.

Delegation also supplies the required supertraits and takes associated types from the field implementation. An existing coherent parent implementation supplies its own methods. For a generic class, state the field's required bound, as in `impl[T: Named] Named for Car[T] by engine`. A qualified import can name the trait. If a method promises to return the outer `Self` and the field implementation returns the field type, supply an override that constructs the outer value.

### Trait Methods On Unions

A union value dispatches a trait method when every member implements the same trait specialization with one contract. One contract means the same receiver mode, parameter modes and types, and owned result type after each member is substituted for `Self`. The active member's implementation runs:

- A `mut self` method mutates the payload in place, and the tag stays fixed.
- An `own self` method consumes the union.

A result written as `Self` that would differ per member is not one contract. Match the member and declare the result union explicitly. There is no duck typing over common method names and no inferred trait intersection.

An `impl` can also name a union type. Its methods then run for a direct call on a value of exactly that union type, whichever member the value holds, and the method reads the member with `match self`:

```aura
trait Named:
    def name(self) -> str


impl Named for int64 | None:
    def name(self) -> str:
        match self:
            case None:
                return "nothing"
            case value:
                return f"int {value}"


def main():
    count: int64 | None = 3
    print(count.name())  # int 3
    missing: int64 | None = None
    print(missing.name())  # nothing
```

Such an `impl` serves direct calls only. It does not make the union satisfy a trait bound or convert to a trait object: both still ask every member to implement the trait.

The same all-member rule decides whether a union satisfies a trait bound. A union type argument satisfies `T: Named` when every member implements that specialization, and every method the bound exposes, supertraits included, has one coherent contract across the members.

- A member without the implementation reports `AU2002`.
- Members whose contracts differ report `AU2999`, the same code as a direct call on the union.

A bounded callee then dispatches each trait call on the active member, exactly as the direct call would.

## Implementation Method Conformance

An implementation can define only methods that belong to the trait. It must provide every signature-only method. It inherits a default method that it omits, and it can override one.

For each explicitly implemented method, conformance compares:

- receiver presence and passing mode: shared `self`, consuming `own self`,
  `mut self`, or none
- ordinary parameter count and substituted types
- each ordinary parameter's resolved owned, shared, or mutable access mode
- owned return type
- the trait method's substituted clone-safety obligations

Ordinary parameter names can differ between the trait and the implementation when their positions and types still match.

The checker rejects the following before any body runs:

- extra methods
- missing required methods
- receiver mismatches
- signature mismatches
- default ordinary arguments added by an implementation method

An explicit implementation MUST NOT strengthen its trait method's clone-safety contract. Its body can rely on obligations that the trait method already inferred. It cannot add a requirement that bound-based callers cannot see. Aura 0.18 has no explicit clone-safety annotation, so generic clone-producing behavior belongs in a trait default body. An implementation that adds such a requirement is rejected with `AU3007`.

An `impl` targeting any builtin type MUST NOT explicitly define or inherit a trait method whose name is a builtin member of that target. This covers:

- the runtime handles `Queue[T]`, `Task[T]`, `TaskGroup`, `random.Rng`, `fs.File`, and the `net` and `process` handles
- the builtin value types, such as `str`, `list[T]`, `dict[K, V]`, `set[T]`, `Duration`, and the scalar types

Builtin member names are reserved for their runtime operation. A collision reports `AU2006`. Rename the trait method to fix it. The check runs after default trait methods are inherited. A trait method whose name does not collide implements and dispatches normally on a builtin target.

## Trait Method Dispatch

For a concrete value, member lookup considers inherent class methods and applicable visible trait implementations. The selected method keeps its declared receiver and argument ownership behavior.

A trait method selected for a concrete value also binds as a method value. Outside a call, `value.method` is a closure over the receiver with the method's complete contract. The receiver rules are in [Closures](/manual/closures#bound-methods).

For a type parameter, only the methods justified by its declared bounds are available:

```aura fragment
def say_hello[T: Greeter](value: T):
    print(value.greet())
```

A specialized trait bound supplies its type arguments:

```aura fragment
def apply[M: Mapper[int32]](mapper: M, value: int32) -> int32:
    return mapper.map(value)
```

A call is ambiguous and rejected when several bounds, or several equally specific implementations, expose an indistinguishable applicable method.

Traits can also declare associated methods without `self`:

```aura fragment
trait Factory:
    def make() -> int32

impl Factory for Widget:
    def make() -> int32:
        return 7

value = Widget.make()
```

Associated trait methods follow the same rules as receiver methods. Concrete and bound-based dispatch enforce the same substituted clone-safety contract.

### Associated Methods Through A Type Parameter

A generic function can call an associated method through its type parameter. The bound must provide the method, and the method must not take `self`:

<<< ../../examples/traits/associated_through_type_param.au{aura}

`T.parse(text)` calls the implementation for the concrete type at each call site. `parse_all[Port]` uses `Port.parse`, and `parse_all[Mode]` uses `Mode.parse`. A generic function that passes its own type parameter on, such as `build[T](seed)`, works the same way.

The compiler makes one copy of such a function for each concrete type list it is called with. Generic functions that make no such call keep one shared body.

These rules apply:

- The call must be in a module-level function. A method of a class or an implementation cannot make it.
- The associated method cannot declare its own type parameters.
- A function that makes the call, directly or through another generic function, cannot be a task target. Start the task with a function that calls it.
- `T.method` without a call is not a value.

## Associated Types

A trait can declare associated types before its methods. Each is a type
that every implementation picks:

```aura fragment
trait Source[T]:
    type Iter: Iterator[T]

    def open(own self) -> Self.Iter
```

Inside the trait, `Self.Iter` names the associated type. The bounds after
the colon are optional; a default method may use what they promise, so a
default body can call `next()` on a `Self.Iter` value here.

An implementation fixes each associated type with a `type` line before its
methods. `Self.Iter` in its method signatures and bodies then means that
type:

```aura fragment
impl Source[int64] for Start:
    type Iter = Countdown

    def open(own self) -> Self.Iter:
        return Countdown(n=self.n)
```

These rules apply:

- An implementation must fix every associated type its trait declares, and
  only those (`AU2002`).
- The fixed type must satisfy the declared bounds, with the trait's type
  arguments substituted (`AU2002`).
- A generic implementation can fix an associated type in terms of its own
  type parameters, as in `type Iter = Generator[T]`.
- A type alias cannot bound a type parameter by a trait with associated
  types yet (`AU2002`). A function, method, class, enum, or implementation
  can, and a trait can name one as a supertrait.

A function or method bound writes only the trait's own arguments, as in
`S: Source[int64]`. Each associated type then becomes a hidden type
parameter of the function, spelled `S.Iter`, which carries the trait's
bounds for it. The function's signature and body can name it, and a call
infers it from the implementation the argument's type has:

```aura
from iter import Generator, IntoIterator


def total[S: IntoIterator[int64]](source: own S) -> int64:
    mut sum = 0
    for value in source:
        sum += value
    return sum


def iterator_of[T, S: IntoIterator[T]](source: own S) -> S.Iter:
    return source.into_iter()


class Numbers:
    values: list[int64]


def walk(values: own list[int64]) -> Generator[int64]:
    for value in values:
        yield value


impl IntoIterator[int64] for Numbers:
    type Iter = Generator[int64]

    def into_iter(own self) -> Self.Iter:
        return walk(self.values)


def main():
    print(total(Numbers(values=[1, 2, 3])))
    print(iterator_of(Numbers(values=[4, 5])).collect())
```

Here `T` in `iterator_of` appears only in the bound, and the call infers it
the same way, from `impl IntoIterator[int64] for Numbers`.

A class or implementation bound works the same way. The class keeps the
type parameters it writes, so `Pipe[T, S]` is still written with two
arguments. Its methods can name `S.Iter`, and constructing the class or
calling a method infers `S.Iter`, and any parameter such as `T` that only
the bound names, from the implementation for `S`:

```aura
from iter import Generator, IntoIterator


class Numbers:
    values: list[int64]


def walk(values: own list[int64]) -> Generator[int64]:
    for value in values:
        yield value


impl IntoIterator[int64] for Numbers:
    type Iter = Generator[int64]

    def into_iter(own self) -> Self.Iter:
        return walk(self.values)


class Pipe[T, S: IntoIterator[T]]:
    source: S

    def open(own self) -> S.Iter:
        return self.source.into_iter()


trait Total:
    def total(own self) -> int64


class Holder[S]:
    source: S


impl[S: IntoIterator[int64]] Total for Holder[S]:
    def total(own self) -> int64:
        mut sum = 0
        for value in self.source:
            sum += value
        return sum


def main():
    print(Pipe(source=Numbers(values=[1, 2])).open().collect())
    print(Holder(source=Numbers(values=[3, 4])).total())
```

An enum bound follows the class rule. `Source[T, S]` keeps its two written
arguments, and constructing a variant infers `S.Iter`, and a `T` that only
the bound names, from the implementation for `S`:

```aura
from iter import IntoIterator


enum Source[T, S: IntoIterator[T]]:
    Ready(items: S)
    Empty


def drain[T, S: IntoIterator[T]](source: own Source[T, S]) -> int64:
    mut count = 0
    match own source:
        case Ready(items):
            for _ in items:
                count += 1
        case Empty:
            pass
    return count


def main():
    print(drain(Source.Ready([1, 2, 3])))
```

### Supertraits With Associated Types

A trait can name a trait with associated types as a supertrait. It writes
the supertrait's own arguments, and it inherits each associated type:

```aura
from iter import Generator, IntoIterator


trait Bag[T]: IntoIterator[T]:
    def size(self) -> int64


class Words:
    items: list[str]


def each(items: own list[str]) -> Generator[str]:
    for item in own items:
        yield item


impl IntoIterator[str] for Words:
    type Iter = Generator[str]

    def into_iter(own self) -> Self.Iter:
        return each(self.items)


impl Bag[str] for Words:
    def size(self) -> int64:
        return len(self.items)


def show[B: Bag[str]](bag: own B):
    print(bag.size())
    for word in bag:
        print(word)


def main():
    show(Words(items=["a", "b"]))
```

`Bag` has `Iter` as an associated type of its own, with the bounds
`IntoIterator` declares for it. These rules apply:

- A bound `B: Bag[str]` names `B.Iter`, and a loop over a `B` value iterates
  `into_iter()`. The methods of `Bag` can name `Self.Iter`.
- `impl Bag[str] for Words` leaves out `type Iter`. The compiler takes it
  from the implementation of `IntoIterator[str]` for `Words`, wherever in
  the module that implementation is written.
- An implementation of `Bag` may still write `type Iter = ...`. The type
  must be the one the supertrait's implementation fixes.
- Without an implementation of the supertrait for the type, the
  implementation of `Bag` reports `AU2002`.
- The same holds through several levels, as in
  `trait SortedBag[T]: Bag[T]`.

The builtin `iter.IntoIterator[T]` trait uses an associated type so that a
`for` loop can consume any value that turns into an iterator. See
[Statements](/manual/statements#iterator-iteration).

Every `list[T]` implements `IntoIterator[T]`, with `iter.ListIter[T]` as its
`Iter`. A function bounded by `S: IntoIterator[T]` therefore takes a list, and
`into_iter()` consumes the list and yields its items in order:

```aura
from iter import IntoIterator


def count[T, S: IntoIterator[T]](source: own S) -> int64:
    mut n = 0
    for _ in source:
        n += 1
    return n


def main():
    print(count(["a", "b"]))
    print([1, 2, 3].into_iter().collect())
```

A `for` loop, comprehension, `enumerate`, or `zip` written directly over a
list still reads the items in place and leaves the list usable. A second
`impl IntoIterator[...] for list[...]` is an error.

## Supertraits

A trait can require one or more supertraits:

```aura fragment
trait Labelled: Named:
    def label(self) -> str:
        return "name=" + self.name()
```

The second colon ends the header. Separate multiple supertraits with commas.

`impl Labelled for User` is valid only when `User` also satisfies `Named` through an applicable implementation. An ordinary implementation of the child trait requires a separate parent implementation. A delegated implementation can forward the parent to its field. A child bound makes the supertrait methods available, and default child methods can call them.

Supertrait types must name known traits with exact arity. Bound and dispatch checking closes the requirements transitively.

A supertrait with associated types is written with its own arguments only. See [Supertraits With Associated Types](#supertraits-with-associated-types).

A module that imports only the child trait can still call the supertrait's methods through a child bound. It does not need to import the supertrait.

## Trait Objects

`dyn Trait` is the type of a value of any type that implements `Trait`. A type parameter is one type chosen at each call. A trait object is chosen at run time, so one list can hold values of many types:

```aura
trait Tool:
    def name(self) -> str
    def run(mut self, input: str) -> str

class Echo:
    prefix: str

class Counter:
    calls: int64

impl Tool for Echo:
    def name(self) -> str:
        return "echo"
    def run(mut self, input: str) -> str:
        return f"{self.prefix}{input}"

impl Tool for Counter:
    def name(self) -> str:
        return "counter"
    def run(mut self, input: str) -> str:
        self.calls += 1
        return f"call {self.calls}"

def newest() -> dyn Tool:
    return Counter(calls=0)

def main():
    mut tools: list[dyn Tool] = [Echo(prefix="> "), Counter(calls=0)]
    tools.append(newest())
    for tool in mut tools:
        print(f"{tool.name()}: {tool.run("hello")}")
    print(tools[0].name())
```

A trait object type is valid wherever a type is: a binding, a parameter, a result, a field, an enum payload, a tuple element, a union member, a list element, a dictionary value, and a generic argument such as `Box[dyn Tool]`. It cannot be a dictionary key or a set element, because it does not define equality.

`dyn` is followed by one trait, with the trait's type arguments when it has them: `dyn Reader[int64]`. A trait with associated types cannot be a trait object. A bare trait name is not a type:

```aura check-fail:AU2050
trait Tool:
    def name(self) -> str

def show(tool: Tool):
    print(tool.name())
```

### Conversion

A value converts to a trait object where a trait object type is expected and the value's type implements the trait. Those places are the ones that already know the type they need: an annotated binding, an assignment to a typed place, an argument, a `return`, a field in a constructor, a payload, and an element of a typed collection literal. The conversion moves the value. Nothing is copied.

`value as dyn Trait` names the conversion where nothing else supplies the type. It gives a binding, a list literal, or a generic call its trait object type without an annotation:

```aura
trait Tool:
    def name(self) -> str

class Echo:
    prefix: str

class Counter:
    calls: int64

impl Tool for Echo:
    def name(self) -> str:
        return "echo"

impl Tool for Counter:
    def name(self) -> str:
        return "counter"

def last[T](items: own list[T]) -> T:
    mut rest = items
    return rest.pop()

def main():
    tools = [Echo(prefix="> ") as dyn Tool, Counter(calls=0)]
    print(len(tools))
    tool = last([Counter(calls=0) as dyn Tool, Echo(prefix="")])
    print(tool.name())
    echo = Echo(prefix="> ")
    print((echo as dyn Tool).name())
    print(echo.prefix)
```

The explicit form converts exactly as the implicit one does. Bound to a name, stored, or passed to an `own` parameter, it moves the value. As the receiver of a `self` method or as a shared argument, it borrows the value for the call, so `echo` above is still usable. The converted value is a new value, so it cannot be a `mut` receiver or a `mut` argument (`AU2051`), and it cannot be the source of a `view`. A type that does not implement the trait reports `AU2002`.

A value of a union type converts when every member implements the trait. The trait object then holds the union's active member. A value of a type parameter converts when a bound of the parameter promises the trait:

```aura
trait Tool:
    def name(self) -> str

class Echo:
    prefix: str

class Counter:
    calls: int64

impl Tool for Echo:
    def name(self) -> str:
        return "echo"

impl Tool for Counter:
    def name(self) -> str:
        return "counter"

def boxed[T: Tool](tool: own T) -> dyn Tool:
    return tool

def main():
    either: Echo | Counter = Counter(calls=0)
    tool: dyn Tool = either
    print(tool.name())
    print(boxed(Echo(prefix="")).name())
```

The conversion applies to one value. A `list[Echo]` does not convert to a `list[dyn Tool]`. Build the list with the trait object annotation instead.

A trait object converts to a trait object of a supertrait of its trait: a `dyn Tool` converts to `dyn Named` when the trait is declared `trait Tool: Named:`. It does not convert back to the type it holds, and it does not convert to a trait object of any other trait.

A `mut` parameter of a trait object type takes a variable that already has exactly that type, because the function may store a value of another type there:

```aura check-fail:AU2051
trait Tool:
    def name(self) -> str

class Echo:
    prefix: str

class Counter:
    calls: int64

impl Tool for Echo:
    def name(self) -> str:
        return "echo"

impl Tool for Counter:
    def name(self) -> str:
        return "counter"

def replace(tool: mut dyn Tool):
    tool = Counter(calls=0)

def main():
    mut echo = Echo(prefix="> ")
    replace(echo)
```

### Calls

A method call on a trait object runs the method of the type the value holds. A default method of the trait runs when that type's `impl` omits the method. The methods of the trait's supertraits are callable too.

A method can be called on a trait object when one call can serve every implementing type:

- it takes `self`, `mut self`, or `own self`
- it declares no type parameters of its own
- `Self` appears nowhere else in its signature

The trait can declare other methods. They stay callable on a value whose type is known and through a type parameter. Calling one on a trait object reports `AU2051`.

A trait object exposes the methods of its trait and its supertraits only. It has no fields, and the methods of the held type that the trait does not declare are not reachable.

A trait object satisfies a bound on its own trait or a supertrait when every method the bound promises can be called on a trait object. So `dyn Tool` can be the `T` of `def run_once[T: Tool](tool: mut T)`.

### Iteration

`dyn Iterator[T]` is a `for` source, and so is a trait object of a trait that extends `Iterator[T]`. A function can return any of several iterator types behind it, and a list can hold iterators of different types:

```aura
from iter import Iterator, Step

class Count:
    next_value: int64
    stop: int64

class Repeat:
    value: int64
    left: int64

impl Iterator[int64] for Count:
    def next(mut self) -> Step[int64]:
        if self.next_value >= self.stop:
            return Step.End
        self.next_value += 1
        return Step.Item(self.next_value - 1)

impl Iterator[int64] for Repeat:
    def next(mut self) -> Step[int64]:
        if self.left == 0:
            return Step.End
        self.left -= 1
        return Step.Item(self.value)

def numbers(repeat: bool) -> dyn Iterator[int64]:
    if repeat:
        return Repeat(value=7, left=2)
    return Count(next_value=0, stop=3)

def main():
    for value in numbers(false):
        print(value)
    sources: list[dyn Iterator[int64]] = [numbers(true), numbers(false)]
    for source in own sources:
        print(source.collect())
```

This prints `0`, `1`, `2`, `[7, 7]`, and `[0, 1, 2]`. The loop calls `next` through the trait object once for each value. The methods of `Iterator[T]`, such as `collect`, are callable on the trait object. A function with an `Iterator[T]` bound accepts one too, because `dyn Iterator[T]` satisfies the bound. See [Iterator Iteration](/manual/statements#iterator-iteration).

### Matching On The Held Type

`match` on a trait object selects on the type of the value it holds. A type arm is spelled `case Type as name:`, the same as a type arm on a [union](/manual/enums-and-match#union-type-patterns):

```aura
trait Shape:
    def area(self) -> int64

class Square:
    side: int64

class Rect:
    w: int64
    h: int64

impl Shape for Square:
    def area(self) -> int64:
        return self.side * self.side

impl Shape for Rect:
    def area(self) -> int64:
        return self.w * self.h

def describe(shape: dyn Shape) -> str:
    match shape:
        case Square as square:
            return f"square of side {square.side}"
        case Rect as rect:
            return f"{rect.w} by {rect.h}"
        case _:
            return f"a shape of area {shape.area()}"

def widen(shape: mut dyn Shape):
    match mut shape:
        case Rect as rect:
            rect.w += 1
        case _:
            pass

def main():
    mut shapes: list[dyn Shape] = [Square(side=2), Rect(w=2, h=3)]
    for shape in mut shapes:
        widen(shape)
    for shape in shapes:
        print(describe(shape))
```

This prints `square of side 2` and `3 by 3`.

- An arm names one type that implements the trait, with its type arguments. It matches that exact type: `float32` is not `float64`, and `case Cell[int64] as cell:` does not match a `Cell[str]`.
- The match ends with `case _:` or a name, because a trait object can hold any type that implements its trait, including a type another module adds later. A match without one reports `AU2013`.
- An arm whose type does not implement the trait can never match, and it reports `AU2013`. So does an arm that names a trait object, such as `case dyn Other as other:`, because a trait object holds a value of a concrete type. A second arm for one type and an arm after the catch-all report `AU2013` too.
- Guards, match expressions, and the three capabilities work as they do on a union. A bare `match` gives a shared binding. `match mut` gives a mutable binding and writes the value back into the trait object when the arm ends, on `return`, `break`, and `continue` too. `match own` moves the value out of the trait object.
- `match tools[i]:` and `match mut tools[i]:` inspect the element where it is. `match own tools[i]:` would copy the element out, so it reports `AU3005`.
- Literal, class, and enum variant patterns do not apply to a trait object. Select the type first, then match the bound value.

A type arm is the way back from a trait object to the type it holds. Nothing else converts one back: `square: Square = shape` reports `AU2002`.

### Ownership

A trait object is an owned value. It moves on assignment and it is never copied:

- It has no `clone()`, and a collection of trait objects has no `copy()`. To copy on purpose, declare a method in the trait that returns a new value.
- It does not define `==`.
- Reading an element out of a collection would copy it, so `tool = tools[0]` reports `AU3005`. Use `view tool = tools[0]`, or take the element out with `pop` or `remove`.
- A method call on an element, `tools[0].run(input)`, borrows the element where it is. So does passing an element to a shared or `mut` parameter.
- A trait object is Transfer only when its trait says so. See [Trait Objects In Tasks](#trait-objects-in-tasks).

### Trait Objects In Tasks

A trait object crosses a task boundary when its trait has `Transfer` as a supertrait. `Transfer` is the prelude trait for the property the compiler derives from a type's structure, described in [Concurrency](/manual/concurrency#typing-rules).

```aura
trait Job: Transfer:
    def run(self) -> int64

class Sum:
    values: list[int64]

impl Job for Sum:
    def run(self) -> int64:
        mut total = 0
        for value in self.values:
            total += value
        return total

def work(job: own dyn Job) -> int64:
    return job.run()

def main() -> None:
    with TaskGroup() as group:
        task = group.start(work, Sum(values=[1, 2, 3]) as dyn Job)
        print(task.result())
```

- `trait Job: Transfer:` admits only Transfer types. An `impl Job for T:` where `T` is not Transfer reports `AU3008` and names the field that is not Transfer.
- So every value a `dyn Job` can hold is Transfer, and `dyn Job` is Transfer. It can be a task argument, a task result, and a `Queue` payload. So can a list, a dictionary, a tuple, a union, or a class that holds one.
- A trait that extends `Job` inherits the property: with `trait Fast: Job:`, `dyn Fast` is Transfer too.
- A trait object of any other trait is not Transfer, and sending one reports `AU3008`.
- No `impl Transfer for T:` is written, and one reports `AU3008`. A type is Transfer when every part of it is.
- `Transfer` is a bound as well. `def send[T: Transfer](value: own T)` accepts every Transfer type and may put `value` in a `Queue[T]` or hand it to a task. A generic implementation states it the same way: `impl[T: Transfer] Job for Box[T]:`.
- `dyn Transfer` holds a value of any Transfer type. It has no methods, so a [type arm](#matching-on-the-held-type) is the way to use the value.

### Representation

A trait object is one handle to a box that holds the value together with its type. A call reads the type from the box and runs that type's implementation. A conversion from a value that is already boxed, such as another erased value, reuses its box.

A `for` loop over a `list[dyn Trait]` lends each element to the body and copies none. A call on a lent element of a class type compares a type number in the box, so it costs a few instructions more than a call the compiler resolves. A `mut self` call on a list element takes the element out and stores it back, as it does for a list of one class.

## Operator Traits

When no builtin numeric or string operator rule applies, an operator requests a trait method:

| Source operator | Trait method |
| --- | --- |
| `left + right` | `Add.add` |
| `left - right` | `Sub.sub` |
| `left * right` | `Mul.mul` |
| `left / right` | `Div.div` |
| `left // right` | `FloorDiv.floor_div` |
| `left % right` | `Mod.mod` |
| `-value` | `Neg.neg` |
| `not value` | `Not.not` |
| `<`, `<=`, `>`, `>=` | `Ord.lt`, `Ord.le`, `Ord.gt`, `Ord.ge` |

Builtin rules come first:

- Builtin numeric `//` and the heterogeneous builtin `Duration // int64` rule take precedence over trait dispatch. Otherwise `//` and `//=` request an applicable `FloorDiv.floor_div` implementation.
- `/` on equal integer operands is rejected with the integer-division teaching diagnostic. It is not dispatched to `Div.div`. `/` still requests `Div.div` for an applicable non-numeric user type.
- The divisor-sign rule for `%` describes builtin numeric remainder. `Mod.mod` on a user type has the semantics of that implementation.

`Ord`, `Add`, `From`, `Eq`, `Hash`, and the marker trait `Transfer` are declared in the builtin prelude, which every module sees without an import (ADR-0069). The prelude implements `Ord[t]` and `Add[t, t]` for every integer type, `float32`, `float64`, and `str`, and `From` for the lossless widenings: a narrower integer into a wider one of the same signedness, an unsigned integer into a wider signed one, and any integer of 32 bits or fewer or `float32` into `float64`. A module that declares or imports its own trait with one of these names uses its own declaration, and the prelude's is not visible in that module. The other operator traits are not predeclared; a module declares them with these shapes:

```aura
trait Add[Rhs, Out]:
    def add(self, rhs: Rhs) -> Out

trait FloorDiv[Rhs, Out]:
    def floor_div(self, rhs: Rhs) -> Out

trait Neg[Out]:
    def neg(self) -> Out

trait Ord[Rhs]:
    def lt(self, rhs: Rhs) -> bool
    def le(self, rhs: Rhs) -> bool
    def gt(self, rhs: Rhs) -> bool
    def ge(self, rhs: Rhs) -> bool
```

`Sub`, `Mul`, `Div`, and `Mod` use the same binary `Rhs, Out` shape as `Add` and `FloorDiv`. `Not` uses the unary `Out` shape. Ordering methods must return `bool`.

Some operators never use traits:

- `and` and `or` do not dispatch through traits.
- Builtin `==` and `!=` are structural and do not dispatch through a trait. This includes recursive structural tuple equality. The prelude `Eq` trait names that equality and cannot replace it: see [Derived Implementations](#derived-implementations).
- Builtin operations take precedence wherever their concrete value rule applies.

An operator that selects a trait method also enforces that method's substituted clone-safety obligations.

## The `Display` Trait

Every module sees a prelude trait that customizes how a value renders. The
prelude declares it as:

```text
trait Display:
    def display(self) -> str
```

Implement it for a class or enum that the same module declares:

```aura
copy class Money:
    cents: int64

impl Display for Money:
    def display(self) -> str:
        return f"${self.cents // 100}.{self.cents % 100:02}"

class Invoice:
    total: Money
    lines: list[Money]

def main():
    price = Money(cents=1250)
    print(price)
    print(f"due: {price}")
    print(str(price) == price.display())
    print(Invoice(total=price, lines=[price, Money(cents=5)]))
```

The program prints `$12.50`, `due: $12.50`, `true`, and
`Invoice(lines=[$12.50, $0.05], total=$12.50)`.

`impl Display for Money` with no body derives `display`, which renders the
fields in declaration order. See [Derived Implementations](#derived-implementations).

`print(value)`, `str(value)`, and an f-string field without a format
specification all call `display`. So does the rendering of a value nested
inside a list, tuple, set, dictionary, class field, enum payload, or union. A
type without an implementation keeps its structural rendering.

An implementation has these rules. `AU2043` reports each violation:

- The target is a class or enum declared in the implementing module. A
  builtin type, a tuple, a union, a type parameter, and another module's type
  are rejected.
- A generic target covers every specialization with distinct type parameters,
  as in `impl[T] Display for Box[T]:`. A specialized target such as
  `Box[int64]` and a bounded parameter such as `T: Ord[T]` are rejected,
  because one type has one rendering.
- A type has at most one `Display` implementation.
- The block defines exactly `def display(self) -> str`. It has a shared
  receiver, no parameters, no type parameters, and an owned `str` result.

A module that declares or imports its own item named `Display` uses that item
instead. Implementations of a user trait named `Display` do not change
rendering.

In an f-string, a value with a `Display` implementation accepts the string
subset of the format grammar: fill, alignment, width, precision, and `s`.
Precision truncates the rendered text first, then padding applies. A sign,
zero padding, a thousands separator, or a numeric type code is `AU2002`.

A `print` call renders its whole line before it writes. If a `display` call
traps, that `print` writes nothing.

## Derived Implementations

A bodyless implementation of `Eq`, `Hash`, `Ord`, or `Display` asks the
compiler to write the methods from the type's fields:

<<< ../../examples/traits/derives.au{aura}

The program prints the newest version, the sorted list, and `true` three
times.

Each derived trait follows the fields of a class in declaration order, and
the variants of an enum in declaration order before their payloads:

| Trait | Methods | What the derived methods do |
| --- | --- | --- |
| `Eq` | `eq(self, other: Self) -> bool` | Returns `self == other`. |
| `Hash` | `hash(self) -> uint64` | Folds the hash of every field into one value. Equal values give equal hashes. |
| `Ord` | `lt`, `le`, `gt`, `ge` | Compares field by field, and the first difference decides. `impl Ord for T` means `impl Ord[T] for T`. |
| `Display` | `display(self) -> str` | Renders `Name(field=value, ...)` with the fields in declaration order, and `Name.Variant(payload, ...)` for an enum. |

### `Eq` And `Hash`

The prelude declares both traits:

```text
trait Eq:
    def eq(self, other: Self) -> bool:
        return self == other

trait Hash:
    def hash(self) -> uint64
```

`==` is structural for every type that has equality, so `Eq` adds no new
comparison. It names that equality as a bound, as in
`def dedupe[T: Eq + Hash](items: list[T])`. An `Eq` implementation keeps the
default `eq`. One that defines `eq` is rejected with `AU2250`.

`Hash` gives a value's hash as a `uint64`, for a hash table or a shard
number written in Aura. The hash of a value is the same on every run and
every platform of one Aura release. It may change between releases, so do
not store it. A hand-written `Hash` must give equal values equal hashes.

The prelude implements `Eq` for the integer types, `float32`, `float64`,
`bool`, and `str`, and `Hash` for the integer types up to 64 bits, `bool`,
and `str`. Floats have no `Hash`, because NaN is not equal to itself.

### Field Types

A derived `Eq` or `Display` accepts any field type. `Eq` needs the type to
have equality when it is used, as `==` does. A derived `Hash` or `Ord`
accepts these field types:

| Field type | `Hash` | `Ord` |
| --- | --- | --- |
| Integers, `bool`, `str` | yes | yes, `false` before `true` |
| `float32`, `float64` | no | yes, NaN after every number, as in [sorting](/manual/collections#stable-sorting) |
| `Duration` | no | yes |
| `list[T]`, tuples | yes | yes, element by element, and a shorter list first when one is a prefix of the other |
| `T \| None` | yes | yes, `None` first |
| A type that implements the trait | yes | yes |
| `dict`, `set`, other unions, callables, trait objects | no | no |

A field of a class or enum without the trait reports `AU2046` and names the
type, so `impl Ord for Labelled` with a field of type `Tag` asks for
`impl Ord for Tag` first.

### Generic Types

A generic type derives for every specialization at once:

```aura
class Pair[T]:
    left: T
    right: T

impl[T] Ord for Pair[T]
impl[T] Display for Pair[T]

def main():
    small: Pair[int64] = Pair(left=1, right=9)
    large: Pair[int64] = Pair(left=2, right=0)
    print(small < large)
    print(small)
```

The program prints `true` and `Pair(left=1, right=9)`.

The compiler bounds each type parameter by the derived trait, `T: Ord[T]` or
`T: Hash`, so `Pair[str]` has an order and `Pair[Tag]` has one only when
`Tag` does. A specialized target such as `impl Ord for Pair[int64]` reports
`AU2046`.

### Derive Rules

`AU2046` reports a derived implementation the compiler cannot write:

- The target is a class or enum declared in the implementing module.
- A generic target covers every specialization, as in `impl[T] Ord for Pair[T]`.
- A derived `Ord` takes no trait arguments other than its own type.
- A derived `Hash` or `Ord` has fields of the types in the table above.

A module that declares or imports its own trait named `Eq`, `Hash`, `Ord`,
or `Display` uses that trait, and a bodyless implementation of it is
rejected with `AU2046`.

## `From` And `try`

When `try` propagates `Result[T, SourceError]` from a function that returns `Result[U, TargetError]`:

- If the error types are equal, no trait is needed.
- Otherwise the checker looks for an applicable `impl From[SourceError] for TargetError` that contains `from`.

The prelude declares the contract:

```aura
trait From[Source]:
    def from(value: own Source) -> Self
```

The checker enforces the selected `From.from` method's clone-safety obligations before it accepts the conversion. At run time the conversion runs before `Result.Err` is returned from the enclosing function. If no applicable conversion exists, `try` is rejected. See [Functions](/manual/functions#try-and-result-returns).

## Current Generic And Trait Boundaries

- Generic arguments are invariant, and there is no general subtyping.
- Type inference is local and contextual, not whole-program.
- Trait and implementation methods cannot give ordinary parameters defaults.
- Generic task targets are permitted when their callable type arguments can be resolved. Bare shared and `own` targets use task-owned captures. `mut` targets are rejected.
- Equal-specificity overlapping implementations are an error at the use site.
- A trait object names one trait. It crosses a task boundary only when that trait has `Transfer` as a supertrait.
- A type alias cannot bound a type parameter by a trait with associated types.
- Clone-safety obligations are inferred, not written. An explicit implementation cannot strengthen the contract inferred by its trait method.

[Current Limits](/manual/current-limits) collects the observable syntax and implementation limits. [Static Semantics](/manual/static-semantics#generics-traits-and-implementations) has the cross-cutting type rules.

## Grammar

[Grammar](/manual/grammar) has the normative productions for type parameters, bounds, explicit specialization, trait declarations, supertraits, `Self`, and implementation blocks.

Classes, enums, functions, methods, traits, and implementations use the declaration-specific parameter forms shown above. Trait methods are signature-only or have a default suite. Implementation methods always use ordinary method-definition syntax.

## Typing Rules

- Generic arguments are invariant and have exact arity.
- Inference is local and contextual. It must resolve every declared parameter and satisfy every substituted bound.
- A parameter that is a union member binds to the argument's remaining members. Unions are renormalized after every substitution.
- A generic body is checked once, universally, before any specialization.
- Trait satisfaction is nominal, through a visible applicable `impl`. It is never structural.
- An implementation must conform after substitution in receiver mode, parameter modes and types, owned return type, clone-safety obligations, and supertrait requirements.
- Dispatch selects one unique applicable implementation of greatest specificity. Equal-best matches are rejected.
- `Self` denotes the enclosing or implementing concrete specialization, and only in its supported declaration contexts.

## Runtime Semantics

Generic construction and calls use the statically resolved specialization. There is no runtime generic inference.

A union value built inside a generic body keeps the body's symbolic member layout until a concrete operation reads it. Every union operation aligns the value to the union it names, by the active member's identity. A `V`-typed union payload flattens into its destination without a nested wrapper. So both execution paths agree on the one normalized value.

Trait member calls and operator calls invoke the statically selected implementation. When the implementation omits a method, the trait default body runs. Source order never resolves overlapping implementations.

`try` invokes the selected `From[Source]` conversion before it constructs the enclosing `Result.Err`.

A call on a [trait object](#trait-objects) reads the held value's type and runs that type's implementation. No other call is resolved at run time, and traits create no runtime reflection. The one implicit conversion is from a value to a trait object of a trait its type implements, at a place that expects the trait object type.

## Ownership And Evaluation Order

Parameter ownership is resolved at the generic declaration and stays stable after specialization. An unresolved bare `T` is shared, even when a later substitution is a copy type. `own T` is the explicit consuming form. Trait and implementation signatures must agree on that resolved mode.

The receiver is evaluated before the ordinary arguments. A selected method keeps its declared receiver and parameter behavior. `From.from` owns its source error.

No generic or trait boundary inserts a hidden clone, coercion, or ownership-mode change. Clone-producing bodies infer obligations, generic calls propagate them, and concrete dispatch discharges them after substitution.

## Diagnostics

| Code | Cause |
| --- | --- |
| `AU1101` | Malformed generic, trait, supertrait, specialization, or implementation syntax. |
| `AU2001` | Unknown type, trait, method, or member. |
| `AU2002` | Inference failure, wrong generic arity, unsatisfied bound, missing trait satisfaction, ambiguous equal-specificity dispatch, invalid specialization, or substituted type mismatch. |
| `AU2003` | An operator that no builtin rule or applicable operator trait supplies. |
| `AU2004` | Call argument binding, and ordinary default arguments in trait methods. |
| `AU2005` | An unsupported `T.method(...)` call: the method takes `self`, declares type parameters, or is called outside a module-level function, or the function is used as a task target or with a type parameter where no concrete type reaches it. |
| `AU2006` | A trait method name that collides with a builtin member. Rename the trait method. |
| `AU2010` | A type parameter that a union-member argument cannot determine. Specialize explicitly. |
| `AU2013` | A type arm over a type parameter. Use `case None` and a catch-all. A `match` on a trait object with no final `case _:`, with an arm whose type does not implement the trait, or with an arm that names a trait object. |
| `AU2050` | An invalid trait object type: a bare trait name used as a type, `dyn` before a name that is not a trait, a trait with associated types, a wrong number of trait arguments, or an `impl` whose target is a trait object type. |
| `AU2051` | An invalid trait object use: a method that cannot be called on a trait object, a trait object standing for a type parameter whose bound promises such a method, a `mut` argument that is not already a trait object, or `value as dyn Trait` as a `mut` receiver or `mut` argument. |
| `AU2043` | An invalid `Display` implementation: a foreign, builtin, tuple, union, or type-parameter target, a target that does not cover every specialization, a bounded parameter, an overlapping implementation, or a `display` method that does not match the trait. |
| `AU2999` | Duplicate or invalid implementations, method-conformance or supertrait failure, unsupported implementation targets, and other generic or trait rejections. |
| `AU3001` | Use after an owned generic value or receiver has moved. |
| `AU3002` | A borrow conflict, or storing through a bare shared generic parameter. |
| `AU3003` | A mutable receiver call through an immutable place. |
| `AU3004` | An invalid ownership mode. |
| `AU3005` | Reading a trait object element out of a collection. Borrow it with `view`, or take it out with `pop` or `remove`. |
| `AU3007` | `clone()` on a trait object or `copy()` on a collection of trait objects. Also an unsafe concrete clone specialization, an unprovable concrete requirement, or an implementation that would strengthen its trait method's clone-safety contract. |

A selected body keeps its own runtime diagnostics:

| Code | Cause |
| --- | --- |
| `AU4001` | General trap. |
| `AU4002` | Arithmetic overflow or underflow. |
| `AU4003` | Bounds or lookup violation. |
| `AU4004` | Zero divisor. |
| `AU4005` | Resource or I/O failure. |

## Backend Support

MIR execution and direct native generation both implement generic functions, classes, enums, and methods, traits, supertraits, default trait bodies, generic and specialized implementations, trait objects, operator dispatch, `Self`, and `From` conversion. MIR is the compiler's mid-level intermediate representation.

Both backends maintain user-trait dispatch on builtin values for noncolliding method names. That includes `Queue[T]`, `Task[T]`, `TaskGroup`, `random.Rng`, `str`, and the builtin collections. Builtin target members always keep builtin dispatch.

The checker gives lowering, analysis, and the language server one resolved specialization and implementation target, including inferred clone-safety obligations. The parity gate rejects dispatch behavior that differs between backends.

## Verification

A trait method can carry a [contract](/manual/contracts#trait-methods).
`aura verify` proves that every implementation keeps it. A call through a
bounded type parameter or through `dyn Trait` then relies on the contract,
whichever type is behind it.

```aura
trait Meter:
    def reading(self) -> int64:
        ensures 0 <= result and result <= 100


class Battery:
    charge: int64

impl Meter for Battery:
    def reading(self) -> int64:
        if self.charge < 0:
            return 0
        if self.charge > 100:
            return 100
        return self.charge


def doubled[M: Meter](meter: M) -> int64:
    ensures 0 <= result and result <= 200
    return meter.reading() * 2


def through_object(meter: dyn Meter) -> int64:
    ensures 0 <= result and result <= 200
    return meter.reading() * 2


def main():
    print(doubled(Battery(charge=70)))
    print(through_object(Battery(charge=170)))
```

`aura verify` proves all 5 checks: `Battery.reading` keeps the trait's
`ensures`, and both callers stay in range for any implementation of `Meter`.
An implementation may weaken the `requires` and strengthen the `ensures` of
the trait method.

See [Verification](/manual/verification) for the report, the options, and what the verifier models.

## Limits And Implementation-Defined Behavior

Aura 0.18 has none of the following:

- associated constants
- higher-kinded parameters
- default type arguments
- `where` clauses
- specialization annotations
- general subtyping
- a separate orphan-rule restriction

A bare target parameter in `impl[T] Trait for T` is unsupported. Equal-specificity overlaps are errors. Ordinary trait and implementation parameters cannot add defaults.

The rules above define inference and dispatch. Source order and backend implementation choices do not.

## Status

Implemented:

- invariant generics, local and contextual inference, and explicit specialization
- nominal traits and bounds, supertraits, and default methods
- associated methods called through a bounded type parameter, such as `T.parse(text)`
- associated types in traits, as bounds on function, class, enum, and `impl` type parameters, and inherited through supertraits
- generic and specialized implementations with unique-most-specific dispatch
- operator traits, `Self`, and `From`-based `try` conversion
- the prelude `Display` trait and its rendering dispatch
- trait objects, `dyn Trait`, with conversion at typed places, `value as dyn Trait`, calls dispatched on the held value, and `match` type arms on the held type
- inferred clone-safety contracts
- type parameters as union members, renormalizing specialization, remainder inference, and universal generic body checks

Ordinary `-> T` return values are owned. Generic functions and methods can instead declare `-> view [mut] T from origin`. Trait implementations preserve the trait declaration's origin slot as well as its specialized pointee type.

Higher-kinded types, general subtyping, and arbitrary blanket implementation targets are unavailable.

## Design Record

- [ADR-0033: Structural Transfer and task-result consumption](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0033-structural-transfer-and-task-results.md)
