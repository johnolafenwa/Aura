# ADR-0444: Calls known while compiling run by name

Status: Accepted.

## Context

The feature tests of the Rust comparison suite found five ordinary ways to write a
program that cost far more than the work in them:

- A decorated function is a module constant that holds a closure. Each call read the
  constant, called the closure through its contract, and built the closures it holds.
- `Array.map(function)` ran in the runtime and called back into the program for every
  element, with the element in a box. `list.map` and `list.filter` read each element
  through a `Lookup`.
- A method that returns a view, `view mut node = graph.node(i)`, copied the element and
  told the caller where it came from. The caller walked there again on every use.
- `self.recent.len()` lends `recent` to a method of one line in a box. A short method
  made and freed that box on every call.
- `for value in mut table[key]` looked `key` up again for every element.

In all of them, the compiler can work out what will run.

## Decision

Five passes on the MIR that the compiler made resolve these before the ownership pass.
They run after proved checks are removed, so the verifier reads the program as
written.

- `static_callables` works out the closure that a decorated constant holds from the code
  of its initializer. Each lambda gets a copy with its captured functions written in, and
  callers call the copy by name. A captured value that only the running program knows,
  such as a text, becomes a module constant that is taken out of the closure once. The
  private operation `callable::__aura_captured` takes it out.
- `array_maps` turns `Array.map` into a loop. Masks stay in the runtime. The lowering of
  `list.map` and `list.filter` reads elements at positions known to be in range, lends
  them to functions that borrow, and copies only the elements that a filter keeps.
- `returned_views` splits a call that returns a view of a list element. A copy of the
  function returns the position, and the caller begins the loan of the element itself.
- `small_methods` puts a method of one block in place of its call when nothing in it can
  fail, call a function, or leave a value to release.
- `loop_entry_loans` begins the loan of a dictionary's entry before a loop over the list
  in it, and ends it on every way out of the loop.

The runtime also keeps a spare box for each few classes in each thread. The next lend
of an object takes it.

## Soundness

- The decorated constant is still made at program start, with every effect of its
  decorators. A caller still reads it first when making it has an effect.
- A call that fails shows the call chain it showed before. The names of copies hold their
  extra part in brackets, which a call chain leaves out. A method that `small_methods`
  removes cannot fail, so no chain can name it.
- A debug build keeps the calls of small methods, so a debugger can stop in them.
- A decorator that chooses what to return, or that does more with a captured function
  than call it, keeps the call of the value.
- A view is split only when every `return` of the function lends an element of one list,
  or one field, reached from the same parameter.
- The entry of a loop is lent early only after the loop has read the length of the list
  in it, and only when nothing in the loop names the dictionary or changes the key.
- A spare box belongs to no task. A lend takes it out before using it, so recursion and
  two lends at once have boxes of their own. A box that something else holds, or that got
  fields of its own, is never kept.

## Consequences

- A program that decorates many functions gets one copy of each lambda for each
  different set of captured functions.
- MIR of a normal build and of a debug build differ in the calls of small methods. The
  test that compares them lowers the normal build with those calls kept.
